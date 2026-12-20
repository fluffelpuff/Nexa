# Security

This is beta software. Do not rely on it as the only barrier around code you do not
trust.

## What the VM enforces

* Binaries are verified before they run.
* Host functions, events and native services must be declared by the host, and
  libraries need an explicit grant.
* Network destinations must be allowed one by one unless the host selects `full`.
* A VM created through the Rust API or WebAssembly sees only files that were shared.
* Features can be disabled per program.

## What it does not do

* **`nxvm run` and `nxvm console` give full filesystem access by default.** Use
  `--fs-mode restricted` or `disabled`.
* There are no memory budgets unless the host sets them, and the `nxvm` command line
  cannot set them. Budgets count logical bytes, not real process memory.
* Native service and display modules are native code and are not sandboxed.
* Standalone executables carry no publisher signature. For macOS targets only an
  ad-hoc signature is written.

Details: [docs/HOSTING.md](docs/HOSTING.md).
