//! Native dependency inspector entry point. No VM is created.
#[path = "../../../src/bin/dynamic_loader.rs"]
mod dynamic_loader;

fn main() {
    std::process::exit(dynamic_loader::ldd(std::env::args_os().skip(1)));
}
