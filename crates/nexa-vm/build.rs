fn main() {
    // Reserve room for one additional PE section header, not payload data.
    // This applies only to the Windows MSVC payload executable.
    if std::env::var_os("CARGO_FEATURE_PAYLOAD_CLI").is_some()
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bin=nxvm=/FILEALIGN:4096");
    }
}
