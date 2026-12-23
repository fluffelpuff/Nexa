//! Native NexaVM embedding API, without the source compiler.
//! Supply external dynamic library bytes explicitly through `linker::Program::link`
//! or `linker::Program::link_with_registry`. Automatic file discovery belongs
//! exclusively to the native command-line tools.
#![deny(unsafe_code)]
pub use nexa::*;

// The foreign-language runtime (VMScript) is not part of Nexa 1.0.0 Beta 2.
// Only the two existing native IPC launchers contain platform FFI.
#[cfg(all(any(unix, windows), not(target_arch = "wasm32")))]
pub mod execution_host;
#[cfg(all(feature = "vmscript", any(unix, windows), not(target_arch = "wasm32")))]
pub mod runtime_host;
#[cfg(all(feature = "vmscript", unix, not(target_arch = "wasm32")))]
#[allow(unsafe_code)]
pub mod runtime_manager;
#[cfg(all(feature = "vmscript", windows, not(target_arch = "wasm32")))]
#[allow(unsafe_code)]
#[path = "runtime_manager_windows.rs"]
pub mod runtime_manager;
#[cfg(all(feature = "vmscript", any(unix, windows), not(target_arch = "wasm32")))]
mod runtime_source;
