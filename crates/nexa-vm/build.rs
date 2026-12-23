use std::path::{Path, PathBuf};

fn main() {
    // Reserve room for one additional PE section header, not payload data.
    // This applies only to the Windows MSVC payload executable.
    if std::env::var_os("CARGO_FEATURE_PAYLOAD_CLI").is_some()
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bin=nxvm=/FILEALIGN:4096");
    }
    embedded_nsi();
}

/// Links the NSI providers named in NEXA_EMBED_NSI ("name=path;name=path") into
/// nxvm. A `.c` file is compiled with -DNEXA_NSI_EMBED=name; an archive
/// (`.a`, `.lib`) must have been built that way. Relative paths start at the
/// source folder. Writes the provider table to OUT_DIR/embedded_nsi.rs.
fn embedded_nsi() {
    println!("cargo:rerun-if-env-changed=NEXA_EMBED_NSI");
    let spec = std::env::var("NEXA_EMBED_NSI").unwrap_or_default();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut names = Vec::<String>::new();
    for entry in spec.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let (name, path) = entry
            .split_once('=')
            .unwrap_or_else(|| panic!("NEXA_EMBED_NSI: expected name=path, got {entry}"));
        let name = name.trim();
        let valid = name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        assert!(
            valid,
            "NEXA_EMBED_NSI: {name} is not a valid name (a-z, 0-9 and _, starting with a letter)"
        );
        assert!(
            !names.iter().any(|n| n == name),
            "NEXA_EMBED_NSI: {name} is named twice"
        );
        assert!(
            std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("wasm32"),
            "NEXA_EMBED_NSI: native NSI providers cannot be embedded into WASM"
        );
        let path = root.join(path.trim());
        let path: PathBuf = path
            .canonicalize()
            .unwrap_or_else(|e| panic!("NEXA_EMBED_NSI: {}: {e}", path.display()));
        println!("cargo:rerun-if-changed={}", path.display());
        match path.extension().and_then(|e| e.to_str()) {
            Some("c") => {
                cc::Build::new()
                    .file(&path)
                    .include(root.join("include"))
                    .define("NEXA_NSI_EMBED", name)
                    .flag_if_supported("-std=c11")
                    .compile(&format!("nexa_nsi_embedded_{name}"));
                println!(
                    "cargo:rerun-if-changed={}",
                    root.join("include/nexa/nsi.h").display()
                );
            }
            Some("a" | "lib") => {
                let directory = path.parent().expect("archive path has a folder");
                let file = path
                    .file_name()
                    .and_then(|f| f.to_str())
                    .expect("UTF-8 archive name");
                println!("cargo:rustc-link-search=native={}", directory.display());
                println!("cargo:rustc-link-lib=static:+verbatim={file}");
            }
            _ => panic!(
                "NEXA_EMBED_NSI: {} must be a .c file or a static archive (.a, .lib)",
                path.display()
            ),
        }
        names.push(name.to_owned());
    }
    let mut table = String::from("extern \"C\" {\n");
    for name in &names {
        table += &format!(
            "    fn nexa_nsi_v1_{name}(operation: u32, token: u64, symbol: *const u8, symbol_len: usize, input: *const u8, input_len: usize, output: *mut *const u8, output_len: *mut usize) -> i32;\n"
        );
    }
    table += "}\n/// Providers linked into this binary, in the order of NEXA_EMBED_NSI.\npub(super) const EMBEDDED: &[(&str, Dispatch)] = &[\n";
    for name in &names {
        table += &format!("    ({name:?}, nexa_nsi_v1_{name}),\n");
    }
    table += "];\n";
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("embedded_nsi.rs");
    std::fs::write(out, table).expect("write embedded NSI table");
}
