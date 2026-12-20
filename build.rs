// Fail even direct Cargo builds if the checked-in development pairing is stale.
/// Checks the checked-in VM/SDK source pairing with Python 3.11+ when it is
/// installed. Building the Rust crates does not require Python: without it the
/// build warns and continues. Panics if the pairing is stale, or if NEXA_PYTHON
/// names an interpreter that cannot run the check.
fn check_pairing() {
    println!("cargo:rerun-if-env-changed=NEXA_PYTHON");
    let explicit = std::env::var_os("NEXA_PYTHON");
    let python = explicit.clone().unwrap_or_else(|| {
        if cfg!(windows) {
            "python".into()
        } else {
            "python3".into()
        }
    });
    let usable = std::process::Command::new(&python)
        .args(["-c", "import sys; sys.exit(sys.version_info < (3, 11))"])
        .status()
        .is_ok_and(|status| status.success());
    if !usable {
        assert!(
            explicit.is_none(),
            "NEXA_PYTHON is not a usable Python 3.11+"
        );
        println!(
            "cargo:warning=Python 3.11+ not found; the NexaVM/SDK source pairing was not checked"
        );
        return;
    }
    let status = std::process::Command::new(python)
        .args(["tools/sync_abi.py", "--check"])
        .status()
        .expect("run the source pairing check");
    assert!(status.success(), "NexaVM/SDK source pairing is stale");
}

/// Registers Cargo rebuild dependencies and checks the checked-in VM/SDK source pairing,
/// see `check_pairing`. Takes no parameters and returns `()`. Writes Cargo directives to
/// standard output. Writes the selected
/// generated library catalog (or an empty bootstrap catalog) into Cargo OUT_DIR.
/// Panics if catalog I/O fails or its source fingerprint is stale.
fn main() {
    for path in [
        "src",
        "crates",
        "stdlib",
        "tools/bundle.py",
        "tools/sync_abi.py",
        "tools/build_distribution.py",
        "tools/build_feature_profile.py",
        "build-bundle.sh",
        "build-native.sh",
        "build-wasm.sh",
        "sdk/web/src",
        "sdk/web/package.json",
        "sdk/web/tsconfig.json",
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        "docs/ABI.md",
        "include/nexa/ndi.h",
        "ABI-FINGERPRINT",
        "sync-abi.sh",
        "build.rs",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    check_pairing();
    println!("cargo:rerun-if-env-changed=NEXA_BUNDLE_RS");
    let destination = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR"))
        .join("embedded_libraries.rs");
    // Bootstrap builds intentionally have no embedded libraries to avoid recursive Cargo calls.
    let content = if let Some(path) = std::env::var_os("NEXA_BUNDLE_RS") {
        let path = std::path::PathBuf::from(path);
        println!("cargo:rerun-if-changed={}", path.display());
        let content = std::fs::read_to_string(path).expect("read generated library catalog");
        let fingerprint = std::fs::read_to_string("ABI-FINGERPRINT").expect("read fingerprint");
        assert_eq!(
            content.lines().next(),
            Some(format!("// ABI-FINGERPRINT: {}", fingerprint.trim()).as_str()),
            "stale library catalog"
        );
        content
    } else {
        "static EMBEDDED_LIBRARIES: &[(&str, &[u8])] = &[];\n".to_owned()
    };
    std::fs::write(destination, content).expect("write embedded library catalog");
}
