//! Native executable entry point.
#[path = "../../../src/bin/nexa.rs"]
mod cli;

/// Delegates process argument handling to the shared CLI. Returns no value; exits on failure.
fn main() {
    cli::main();
}
