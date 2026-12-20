# Building a release

## Requirements

* Rust 1.88.0 (selected by `rust-toolchain.toml`)
* Python 3.11 or newer
* Node.js and npm
* Chrome or Chromium; set `NEXA_BROWSER` if it is not found

## Single builds

| Script | Result |
|---|---|
| `./build-native.sh` | `nexac`, `nxvm`, `nxldd` in `target/release` |
| `./build-wasm.sh` | `nexavm.wasm` plus gzip and Brotli copies |
| `./build-sdk.sh` | Web SDK package in `target/sdk` |
| `./build.sh` | All of the above |
| `./build-bundle.sh` | The catalog of built-in libraries from `stdlib/` |

Templates for standalone executables are built with
`python3 tools/build_distribution.py standalone-elf`, `standalone-pe`,
`standalone-macho` or `standalone-all`. They need the toolchains of those targets.

## release.sh

`./release.sh` builds, tests, fuzzes and packages one release into
`target/releases/nexa-VERSION`.

* The version in `sdk/web/package.json` and `Cargo.toml` must match and be `1.0.0`
  or `X.Y.Z-rc.N`.
* An existing release directory is never overwritten.
* It rebuilds everything a second time and requires identical bytes.

The package holds the three executables, the WebAssembly module, the SDK package,
`ABI-FINGERPRINT`, `LICENSE`, `THIRD-PARTY-LICENSES.txt`,
`RUST-STD-COPYRIGHT.html`, `ABI.md`, `RELEASE.md`, the logs, `release.json` and
SHA-256 lists of the sources and of the package.

## Licences of third-party code

```bash
python3 tools/third_party_licenses.py --out THIRD-PARTY-LICENSES.txt
```

This writes the licence texts of the crates and C code that are linked into
`nexac`, `nxvm`, `nxldd`, the C library and `nexavm.wasm`. It reads
`Cargo.lock`, so run `cargo fetch` first. `--target TRIPLE` covers another
system, for example the target of a standalone executable. The command fails if
a dependency has no licence text.

The Rust standard library is not in that file. Its notices are
`share/doc/rust/COPYRIGHT-library.html` under `rustc --print sysroot`.

## Not part of this version

The source tree contains code for foreign languages (`vmscript`) and native code
execution (`native-execution`). Both Cargo features are off by default and
`tools/build_distribution.py` rejects VMScript.
