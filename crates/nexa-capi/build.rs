/// Warns when the library is built with a profile that cannot report internal
/// errors to the caller.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_PANIC").as_deref() == Ok("abort") {
        println!("cargo:warning=panic=abort: an internal error ends the host process; build with `cargo build --profile capi -p nexa-capi`");
    }
}
