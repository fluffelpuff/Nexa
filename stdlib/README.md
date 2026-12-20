# Built-in libraries

This directory is scanned at build time. Every library found here is compiled and
embedded into `nexac`, `nxvm` and `nexavm.wasm`. It currently holds no libraries;
the standard packages listed in [STDLIB.md](../docs/STDLIB.md) are implemented in
Rust.

A library is a directory with a `library.toml`:

```toml
[library]
module = "vendor/name"
version = "0.1.0"

[build]
sources = ["src/**/*.nxsh"]
dependencies = []
```

Every `.nxsh` and `.nxpp` file must be covered by such a manifest. A library declares
the host functions and components it needs in a `#registry` block in its sources. It
cannot grant itself access: the host grants it when the program runs, see
[HOSTING.md](../docs/HOSTING.md#grants).
