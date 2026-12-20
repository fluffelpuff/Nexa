//! Embed payload VM resources only when a standalone toolchain is built.
fn main() {
    println!("cargo:rerun-if-env-changed=NEXA_PAYLOAD_TEMPLATES");
    println!("cargo:rerun-if-env-changed=NEXA_PAYLOAD_FORMAT");
    let mut source = String::from("static PAYLOAD_TEMPLATES: &[(&str, &[u8])] = &[\n");
    if let Some(dir) = std::env::var_os("NEXA_PAYLOAD_TEMPLATES") {
        let dir = std::path::PathBuf::from(dir);
        let format = std::env::var("NEXA_PAYLOAD_FORMAT").unwrap_or_else(|_| "elf".into());
        let systems: &[&str] = match format.as_str() {
            "elf" => &["linux", "android", "freebsd", "netbsd"],
            "pe" => &["windows"],
            "macho" => &["macos"],
            "all" => &["linux", "android", "freebsd", "netbsd", "windows", "macos"],
            _ => panic!("unsupported payload template format"),
        };
        for os in systems {
            for arch in ["x86_64", "arm64"] {
                let name = format!("{os}-{arch}");
                let path = dir.join(&name);
                println!("cargo:rerun-if-changed={}", path.display());
                let absolute = path.canonicalize().expect("missing payload template");
                assert!(absolute.is_file(), "payload template is not a file");
                source.push_str(&format!(
                    "({name:?}, include_bytes!({:?})),\n",
                    absolute.to_str().expect("template path UTF8")
                ));
            }
        }
    }
    source.push_str("];\n");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    std::fs::write(out.join("payload_templates.rs"), source)
        .expect("write payload template resource list");
}
