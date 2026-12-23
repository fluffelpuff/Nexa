#!/usr/bin/env bash
# Qualify and package a release candidate after native, browser and fuzz checks.
# Requires Rust, Node, npm and Chrome/Chromium (NEXA_BROWSER overrides discovery).
# Writes a new directory under target/releases; refuses to overwrite an existing release.

set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"

# Accept the 1.0.0 release preparation version or an RC version; reject mismatched metadata.
version=$(node -p "JSON.parse(require('node:fs').readFileSync('sdk/web/package.json','utf8')).version")
[[ "$version" == 1.0.0 || "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-rc\.[0-9]+$ ]] || { echo 'Expected 1.0.0 or a release candidate package version' >&2; exit 1; }
grep -Fxq "version = \"$version\"" Cargo.toml || { echo 'Cargo/npm version mismatch' >&2; exit 1; }

# Allow an explicit browser override; otherwise probe supported executable locations.
if [[ -z "${NEXA_BROWSER:-}" ]]; then
  for candidate in '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' '/Applications/Chromium.app/Contents/MacOS/Chromium' chromium chromium-browser google-chrome; do
    if [[ -x "$candidate" ]]; then
      NEXA_BROWSER=$candidate
      break
    fi
    if command -v "$candidate" >/dev/null 2>&1; then
      NEXA_BROWSER=$(command -v "$candidate")
      break
    fi
  done
fi
: "${NEXA_BROWSER:?Set NEXA_BROWSER to a working Chrome/Chromium executable}"
export NEXA_BROWSER
host=$(rustc -vV | sed -n 's/^host: //p')
output="$PWD/target/releases/nexa-$version"
[[ ! -e "$output" ]] || { echo "Release already exists at $output" >&2; exit 1; }
mkdir -p target/releases

# Stage artifacts and qualification logs before publishing the release directory.
work=$(mktemp -d "$PWD/target/releases/.rc.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/package/logs"

# Install locked SDK dependencies and collect logs for every qualification gate.
npm ci --prefix sdk/web --ignore-scripts --no-audit --no-fund 2>&1 | tee "$work/package/logs/dependencies.log"
./build.sh 2>&1 | tee "$work/package/logs/build.log"

# The licence texts must travel with the binaries. A dependency without a text stops the release.
python3 tools/third_party_licenses.py --out "$work/package/THIRD-PARTY-LICENSES.txt" 2>&1 | tee "$work/package/logs/licenses.log"
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" "$work/package/RUST-STD-COPYRIGHT.html"
./test.sh 2>&1 | tee "$work/package/logs/test.log"
NEXA_FUZZ_CASES=10000 ./fuzz.sh 2>&1 | tee "$work/package/logs/fuzz.log"

# Select the native executable suffix for reproducibility and packaging.
suffix=
if [[ -f target/release/nexac.exe ]]; then suffix=.exe; fi

# Compare the shipped artifacts with fresh outputs from the same source tree. The
# rebuild starts from nothing but uses the same folders: the OpenSSL built into nxvm
# keeps its install folder (under target/release/build) in the binary, and the
# Apple linker's UUID depends on the object file paths, so another folder gives
# other bytes. The tested first build is restored and packaged afterwards.
{
  export NEXA_BUNDLE_RS="$PWD/target/embedded/bundle.rs"
  mkdir -p "$work/first"
  mv target/release target/wasm32-unknown-unknown "$work/first/"
  cargo build --locked --offline --release -p nexa-compiler --bin nexac
  cargo build --locked --offline --release -p nexa-vm --bin nxvm --bin nxldd
  cargo build --locked --offline --release -p nexa-wasm --lib --target wasm32-unknown-unknown
  cmp "$work/first/release/nexac$suffix" "target/release/nexac$suffix"
  cmp "$work/first/release/nxvm$suffix" "target/release/nxvm$suffix"
  cmp "$work/first/release/nxldd$suffix" "target/release/nxldd$suffix"
  cmp "$work/first/wasm32-unknown-unknown/release/nexavm.wasm" target/wasm32-unknown-unknown/release/nexavm.wasm
  rm -rf -- target/release target/wasm32-unknown-unknown
  mv "$work/first/release" "$work/first/wasm32-unknown-unknown" target/
  (cd sdk/web && npm pack --pack-destination "$work")
  cmp "target/sdk/nexa-web-$version.tgz" "$work/nexa-web-$version.tgz"
  echo 'Native, WASM and SDK artifact byte comparisons passed.'
} 2>&1 | tee "$work/package/logs/reproducibility.log"

# Copy only qualified distribution artifacts into the release package.
cp "target/release/nexac$suffix" "$work/package/nexac-$host$suffix"
cp "target/release/nxvm$suffix" "$work/package/nxvm-$host$suffix"
cp "target/release/nxldd$suffix" "$work/package/nxldd-$host$suffix"
cp target/wasm32-unknown-unknown/release/nexavm.wasm{,.gz,.br} "$work/package/"
cp "target/sdk/nexa-web-$version.tgz" ABI-FINGERPRINT LICENSE docs/ABI.md docs/RELEASE.md "$work/package/"
node --input-type=module - "$work/package" "$host" <<'JS'
import {readFileSync, readdirSync, writeFileSync} from 'node:fs';
import {join, relative} from 'node:path';
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {ABI_VERSION, ABI_VERSION_CODE, ABI_FINGERPRINT} from './sdk/web/dist/index.js';
const [destination, host] = process.argv.slice(2);
const version = JSON.parse(readFileSync('sdk/web/package.json')).version;
/**
 * Computes the SHA-256 digest of a file without modifying it.
 * @param {string} file - Path to a readable file.
 * @returns {string} Lowercase hexadecimal SHA-256 digest.
 * @throws {Error} If the file cannot be read.
 */
const hash = file => createHash('sha256').update(readFileSync(file)).digest('hex');
/**
 * Enumerates source or package files recursively in sorted relative-path order.
 * @param {string} directory - Directory to enumerate.
 * @param {string} [root=directory] - Base path used for relative names.
 * @returns {string[]} Sorted paths relative to root.
 * @throws {Error} If a directory cannot be read.
 */
function files(directory, root = directory) {
  return readdirSync(directory, {withFileTypes: true})
    .filter(
      /** @param {import('node:fs').Dirent} entry - Directory entry.
       * @returns {boolean} Whether the entry belongs in the manifest. */
      entry => !['target', 'node_modules', '.git'].includes(entry.name)
    )
    .flatMap(
      /** @param {import('node:fs').Dirent} entry - Included directory entry.
       * @returns {string[]} Descendant paths or the relative file path.
       * @throws {Error} If recursive enumeration fails. */
      entry => entry.isDirectory() ? files(join(directory, entry.name), root) : [relative(root, join(directory, entry.name))]
    )
    .sort();
}
// Record the input tree independently of the distribution checksums.
const sources = files('.').map(
  /** @param {string} file - Source path relative to the repository.
   * @returns {string} Source checksum manifest line.
   * @throws {Error} If hashing fails. */
  file => `${hash(file)}  ${file}`
).join('\n') + '\n';
writeFileSync(join(destination, 'SOURCE-SHA256SUMS'), sources);
writeFileSync(join(destination, 'release.json'), JSON.stringify({
  version, abiVersion: ABI_VERSION, abiVersionCode: ABI_VERSION_CODE, fingerprint: ABI_FINGERPRINT,
  host, rustc: execFileSync('rustc', ['--version'], {encoding: 'utf8'}).trim(),
  node: process.version, npm: execFileSync('npm', ['--version'], {encoding: 'utf8'}).trim(),
  typescript: JSON.parse(readFileSync('sdk/web/node_modules/typescript/package.json')).version,
  browser: execFileSync(process.env.NEXA_BROWSER || 'chromium', ['--version'], {encoding: 'utf8'}).trim(),
  qualification: 'passed',
  checks: ['native-unit-integration-cli', 'real-browser-wasm', 'installed-sdk-browser', 'deterministic-fuzz', 'artifact-byte-reproducibility'],
  sourceManifestSha256: hash(join(destination, 'SOURCE-SHA256SUMS')),
}, null, 2) + '\n');
// Include release metadata and logs, but not the checksum file being written.
const checksums = files(destination).map(
  /** @param {string} file - Package-relative path.
   * @returns {string} Package checksum manifest line.
   * @throws {Error} If hashing fails. */
  file => `${hash(join(destination, file))}  ${file}`
).join('\n') + '\n';
writeFileSync(join(destination, 'SHA256SUMS'), checksums);
JS

# Publish the staged directory only after manifests and checksums are generated.
mv "$work/package" "$output"
printf 'Release candidate verified and packaged at %s\n' "$output"
