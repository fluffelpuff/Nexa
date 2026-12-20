#!/usr/bin/env bash
# Run the deterministic Rust fuzz regression suite.
# NEXA_FUZZ_CASES controls the iteration count (default: 10000).
# NEXA_FUZZ_SEED picks the first generated program (default: 1).

set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
export NEXA_FUZZ_CASES=${NEXA_FUZZ_CASES:-10000}
cargo test -p nexa-core --locked --test fuzz -- --nocapture

# Changed layouts of source files, and changed bytecode and assembly that still runs.
cargo test -p nexa-core --locked --release --test syntax_stability -- --nocapture
cargo test -p nexa-core --locked --release --test bytecode_fuzz -- --nocapture

# Generated programs, compared with a reference evaluator written in the test.
unset NEXA_FUZZ_WASM
cargo test -p nexa-core --locked --release --test grammar_fuzz -- --nocapture

# Expressions, programs and declarations again in the WebAssembly VM, at most 10000 each.
if [[ -f target/wasm32-unknown-unknown/release/nexavm.wasm && -f sdk/web/dist/abi.js ]] && command -v node >/dev/null; then
  programs=$(mktemp -d)
  trap 'rm -rf -- "$programs"' EXIT
  NEXA_FUZZ_WASM=$programs NEXA_FUZZ_CASES=$((NEXA_FUZZ_CASES < 10000 ? NEXA_FUZZ_CASES : 10000)) \
    cargo test -p nexa-core --locked --release --test grammar_fuzz
  node tools/fuzz_wasm.mjs "$programs"
else
  echo 'WebAssembly comparison skipped: build the WebAssembly VM and the Web SDK with ./test.sh first' >&2
fi
