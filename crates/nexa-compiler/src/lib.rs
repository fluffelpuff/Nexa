//! NX# and NX++ source compiler for Nexa. Does not depend on NexaVM.
#![deny(unsafe_code)]
pub use nexa::*;
pub mod compiler;
mod export_config;
