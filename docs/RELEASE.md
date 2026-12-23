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
* It builds everything a second time from nothing, in the same folders, and
  requires identical bytes. The folders must stay the same because the OpenSSL in
  `nxvm` keeps its install folder in the binary.

The package holds the three executables, the WebAssembly module, the SDK package,
`ABI-FINGERPRINT`, `LICENSE`, `THIRD-PARTY-LICENSES.txt`,
`RUST-STD-COPYRIGHT.html`, `ABI.md`, `RELEASE.md`, the logs, `release.json` and
SHA-256 lists of the sources and of the package.

## package.sh

`./package.sh` runs on a Mac after `./release.sh` and builds the files offered for
download into `target/packages/nexa-VERSION`:

| File | For | Installs to |
|---|---|---|
| `Nexa-VERSION-macos-arm64.pkg`, `-x64.pkg` | macOS, Apple silicon or Intel | `/usr/local/bin` |
| `Nexa-VERSION-windows-x64.msi` | Windows x64 | `C:\Program Files\Nexa`, added to the system `PATH` |
| `nexa_VERSION-1_amd64.deb`, `_arm64.deb` | Debian, Ubuntu | `/usr/bin` |
| `nexa-VERSION-1.x86_64.rpm`, `.aarch64.rpm` | Fedora, RHEL | `/usr/bin` |
| `nexa-VERSION-TARGET.tar.gz` or `.zip` | macOS, Linux, FreeBSD, Windows, WebAssembly | unpack anywhere |
| `nexa-web-VERSION.tgz`, `nexa-angular-VERSION.tgz` | npm | |
| `SHA256SUMS` | the checksums of all files | |

Each package holds `nexac`, `nxvm`, `nxldd`, `LICENSE` and the
`THIRD-PARTY-LICENSES.txt` of its target. The Linux programs need glibc 2.28 or
newer. Uninstalling the `.msi` removes the `PATH` entry again. A newer `.msi`
replaces an installed one, also with the same version number.

It needs `pkgbuild` and `productbuild` (part of macOS), the Rust targets of the
table, `cargo-zigbuild` with `zig`, `nfpm` and `msitools`:

```bash
brew install nfpm msitools zig
cargo install cargo-zigbuild
```

**The packages are not signed.** macOS asks for confirmation before it opens an
unsigned `.pkg` (in System Settings, Privacy & Security), and Windows SmartScreen
warns before the `.msi` starts. Signing needs an Apple Developer ID and a Windows
code-signing certificate.

Only the macOS packages can be checked on the Mac that builds them. Install the
others on their systems before publishing them.

To remove Nexa installed from a macOS package:

```bash
sudo rm /usr/local/bin/nexac /usr/local/bin/nxvm /usr/local/bin/nxldd
sudo rm -r /usr/local/share/doc/nexa
sudo pkgutil --forget io.github.fluffelpuff.nexa
```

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
