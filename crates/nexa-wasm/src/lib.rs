//! NexaVM WebAssembly guest ABI over the runtime-only core.
#![deny(unsafe_code)]
pub use nexa::*;
#[cfg(any(target_arch = "wasm32", test))]
mod wasm;
