# Contributing

## Setup

Rust 1.88.0 (selected by `rust-toolchain.toml`), Python 3.11 or newer, Node.js with
npm, and Chrome or Chromium (`NEXA_BROWSER` overrides the search).

```bash
cargo fetch --locked
```

```bash
npm ci --prefix sdk/web
```

## Before a change is done

```bash
./test.sh
```

```bash
cargo fmt --all -- --check
```

```bash
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
```

The CI workflow in `.github/workflows/qualification.yml` runs the same checks.
`./fuzz.sh` runs the deterministic fuzz tests.

## Source fingerprint

The build fails with `NexaVM/SDK source pairing is stale` after changes to Rust or
SDK sources, the build scripts, the C headers or `docs/ABI.md`. Regenerate it:

```bash
./sync-abi.sh --write
```

## Conventions

* NX# and NX++ comments are `/** ... **/` only.
* Documentation describes what the code does. Check examples by compiling them.
