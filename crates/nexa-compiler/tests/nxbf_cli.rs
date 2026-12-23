//! The compiler's NX++/NX#/assembly output uses the same named NXBF container.
#![cfg(feature = "compiler-cli")]

use nexa::binary::nxbf;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "nexa-nxbf-cli-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("temporary directory: {e}"),
            }
        }
    }
    fn file(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        path
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_nexac"))
}
fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
fn compile(source: &Path, binary: &Path, options: &[&str]) -> Vec<u8> {
    success(
        command()
            .arg("compile")
            .args(options)
            .arg("--out")
            .arg(binary)
            .arg(source)
            .output()
            .unwrap(),
    );
    fs::read(binary).unwrap()
}

#[test]
fn nxpp_output_and_compiler_inspection_use_nxbf() {
    let scratch = Scratch::new();
    let source = scratch.file("Main.nxpp", "fn Main() {}\n");
    let binary = scratch.0.join("Main.nxb");
    let bytes = compile(&source, &binary, &[]);
    assert_eq!(&bytes[..5], b"NXBF\0");
    let container = nxbf::decode(&bytes).unwrap();
    assert!(container.sections.contains_key(nxbf::LINK));
    assert!(container.sections.contains_key(nxbf::CODE));
    for name in [nxbf::STATE, nxbf::FILES, nxbf::FOREIGN, nxbf::UI] {
        assert!(!container.sections.contains_key(name));
    }
    let module = nxbf::decode_verified(&bytes).unwrap();
    assert!(module.functions.iter().any(|f| f.name == "Main"));
    for subcommand in ["verify", "exports", "disasm"] {
        let output = success(command().arg(subcommand).arg(&binary).output().unwrap());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains(if subcommand == "verify" {
            "valid NXBF"
        } else {
            "Main"
        }));
    }
}

#[test]
#[cfg(not(feature = "without-assembly"))]
fn assembly_output_uses_nxbf() {
    let scratch = Scratch::new();
    let source = scratch.file("Main.nxasm", "fn Main() -> void { Return; }\n");
    let bytes = compile(&source, &scratch.0.join("Main.nxb"), &[]);
    let module = nxbf::decode_verified(&bytes).unwrap();
    assert_eq!(
        module.execution.source_features,
        Some(nexa::features::SOURCE_ASSEMBLY)
    );
    assert_eq!(module.functions[0].code, vec![nexa::Op::Return]);
}

#[test]
#[cfg(not(any(
    feature = "without-nxsharp",
    feature = "without-components",
    feature = "without-ndi"
)))]
fn nxsharp_output_sets_ui_flag_from_section_presence() {
    let scratch = Scratch::new();
    let source = scratch.file("Main.nxsh", "virtual component Main() {\n}\n");
    let bytes = compile(&source, &scratch.0.join("Main.nxb"), &[]);
    assert_eq!(&bytes[..5], b"NXBF\x02");
    assert!(nxbf::decode(&bytes)
        .unwrap()
        .sections
        .contains_key(nxbf::UI));
    assert!(
        nxbf::decode_verified(&bytes)
            .unwrap()
            .ui
            .unwrap()
            .virtual_root
    );
}

#[test]
#[cfg(not(any(feature = "without-dynlibs", feature = "without-int")))]
fn library_output_contains_export_contracts_and_library_flag() {
    let scratch = Scratch::new();
    let source = scratch.file("Math.nxpp", "export fn Answer() int {\n\treturn 42;\n}\n");
    let bytes = compile(
        &source,
        &scratch.0.join("Math.nxdynlb"),
        &["--library", "--module", "demo/math"],
    );
    assert_eq!(&bytes[..5], b"NXBF\x01");
    let module = nxbf::decode_verified(&bytes).unwrap();
    assert_eq!(module.identity.as_deref(), Some("demo/math"));
    assert!(module.function_exports.iter().any(|f| f.name == "Answer"));
}

#[test]
#[cfg(not(any(feature = "without-resources", feature = "without-string")))]
fn embedded_resource_survives_compiler_nxbf_output() {
    let scratch = Scratch::new();
    scratch.file("data.txt", "Nexa resource\n");
    let source = scratch.file("Main.nxpp", "#embed\n\tstring TEXT = \"data.txt\"\n#end\nfn Main() {}\nexport fn Read() string {\n\treturn TEXT;\n}\n");
    let bytes = compile(&source, &scratch.0.join("Main.nxb"), &[]);
    assert!(nxbf::decode(&bytes)
        .unwrap()
        .sections
        .contains_key(nxbf::FILES));
    let module = nxbf::decode_verified(&bytes).unwrap();
    assert_eq!(
        module.execution.embedded_resources[0].data.as_slice(),
        b"Nexa resource\n"
    );
    assert!(module.functions.iter().find(|f| f.name == "Read").unwrap().code.iter().any(|op|
        matches!(op, nexa::Op::Const(v) if *v == nexa::Value::text("Nexa resource\n").unwrap())));
}

#[test]
fn wasm_compiler_output_and_foreign_rejection() {
    let scratch = Scratch::new();
    let source = scratch.file("Main.nxpp", "fn Main() {}\n");
    let bytes = compile(
        &source,
        &scratch.0.join("Main.nxb"),
        &["--target", "wasm32-unknown-unknown"],
    );
    assert!(nxbf::decode_verified(&bytes).is_ok());
    let source = scratch.file("Foreign.nxpp", "#scriptrun python Calculator\n\t#export fn F() int;\n\tdef F(): return 42\n#end\nfn Main() {}\n");
    let path = scratch.0.join("Foreign.nxb");
    let output = command()
        .args(["compile", "--target", "wasm32-unknown-unknown", "--out"])
        .arg(&path)
        .arg(&source)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let expected = if cfg!(feature = "vmscript") {
        "not supported for the WebAssembly target"
    } else {
        nexa::foreign::VMSCRIPT_UNAVAILABLE
    };
    assert!(String::from_utf8_lossy(&output.stderr).contains(expected));
    assert!(!path.exists());
}

#[test]
#[cfg(all(
    feature = "vmscript",
    feature = "scriptrun-python",
    not(feature = "without-int")
))]
fn native_foreign_output_uses_foreign_and_files_sections() {
    let scratch = Scratch::new();
    let source = scratch.file("Main.nxpp", "#scriptrun python Calculator\n\t#export fn F() int;\n\tdef F(): return 42\n#end\nfn Main() {}\n");
    let bytes = compile(&source, &scratch.0.join("Main.nxb"), &[]);
    let container = nxbf::decode(&bytes).unwrap();
    assert!(container.sections.contains_key(nxbf::FILES));
    assert!(container.sections.contains_key(nxbf::FOREIGN));
    let module = nxbf::decode_verified(&bytes).unwrap();
    assert_eq!(module.execution.foreign_bindings.len(), 1);
    assert!(module.execution.foreign_bindings[0]
        .files
        .contains_key("Calculator.py"));
}

#[test]
#[cfg(not(any(feature = "without-dynlibs", feature = "without-int")))]
fn nxbf_dynlib_imports_and_transitive_link_check() {
    use nexa::{binary, linker::Program};
    let scratch = Scratch::new();
    let leaf = scratch.file("Leaf.nxpp", "export fn Answer() int {\n\treturn 42;\n}\n");
    let leaf_path = scratch.0.join("Leaf.nxdynlb");
    let leaf_bytes = compile(&leaf, &leaf_path, &["--library", "--module", "demo/leaf"]);
    let (_, library, metadata) = binary::read_linking_metadata(&leaf_bytes).unwrap();
    assert!(library);
    assert_eq!(metadata.identity.as_deref(), Some("demo/leaf"));
    assert!(metadata.function_exports.iter().any(|e| e.name == "Answer"));
    let middle = scratch.file(
        "Middle.nxpp",
        "@use demo::leaf\nexport fn Forward() int {\n\treturn leaf::Answer();\n}\n",
    );
    let middle_path = scratch.0.join("Middle.nxdynlb");
    let middle_bytes = compile(
        &middle,
        &middle_path,
        &[
            "--library",
            "--module",
            "demo/middle",
            "--lib",
            leaf_path.to_str().unwrap(),
        ],
    );
    let main = scratch.file(
        "Main.nxpp",
        "@use demo::middle\nfn Main() {\n\tint n = middle::Forward();\n}\n",
    );
    let main_path = scratch.0.join("Main.nxb");
    let main_bytes = compile(
        &main,
        &main_path,
        &[
            "--lib",
            middle_path.to_str().unwrap(),
            "--lib",
            leaf_path.to_str().unwrap(),
        ],
    );
    let libs = vec![
        ("demo/middle".into(), middle_bytes),
        ("demo/leaf".into(), leaf_bytes),
    ];
    Program::check_links(&main_bytes, &libs).unwrap();
    assert!(Program::check_links(&main_bytes, &libs[..1]).is_err());
    let wrong = vec![("demo/leaf".into(), libs[0].1.clone()), libs[1].clone()];
    assert!(Program::check_links(&main_bytes, &wrong).is_err());
    success(
        command()
            .arg("link-check")
            .arg("--lib")
            .arg(&middle_path)
            .arg("--lib")
            .arg(&leaf_path)
            .arg(&main_path)
            .output()
            .unwrap(),
    );
    assert!(!command()
        .arg("link-check")
        .arg("--lib")
        .arg(&middle_path)
        .arg(&main_path)
        .output()
        .unwrap()
        .status
        .success());
}

#[test]
#[cfg(not(any(
    feature = "without-assembly",
    feature = "without-dynlibs",
    feature = "without-int"
)))]
fn assembler_imports_nxbf_dynlib() {
    let scratch = Scratch::new();
    let leaf = scratch.file("Math.nxpp", "export fn Answer() int {\n\treturn 42;\n}\n");
    let lib_path = scratch.0.join("Math.nxdynlb");
    let lib = compile(&leaf, &lib_path, &["--library", "--module", "demo/math"]);
    let main = scratch.file("Main.nxasm", "import math \"demo/math\"; fn Main() -> void { CallImport \"demo/math\", Answer; Pop; Return; }\n");
    let bytes = compile(
        &main,
        &scratch.0.join("Main.nxb"),
        &["--lib", lib_path.to_str().unwrap()],
    );
    nexa::linker::Program::check_links(&bytes, &[("demo/math".into(), lib)]).unwrap();
}

#[test]
#[cfg(not(any(feature = "without-dynlibs", feature = "without-int")))]
fn nxbf_linking_metadata_does_not_replace_full_verification() {
    let scratch = Scratch::new();
    let leaf = scratch.file("Math.nxpp", "export fn Answer() int {\n\treturn 42;\n}\n");
    let lib = compile(
        &leaf,
        &scratch.0.join("Math.nxdynlb"),
        &["--library", "--module", "demo/math"],
    );
    let container = nxbf::decode(&lib).unwrap();
    let code = nxbf::Section {
        name: nxbf::CODE,
        required: true,
        payload: &[0xff],
    };
    let corrupt = nxbf::encode(container.header, &[code, container.sections[nxbf::LINK]]).unwrap();
    let (_, library, metadata) = nexa::binary::read_linking_metadata(&corrupt).unwrap();
    assert!(library);
    assert_eq!(metadata.identity.as_deref(), Some("demo/math"));
    assert!(nexa::binary::decode(&corrupt).is_err());
    assert!(nexa::linker::Program::check_links(&corrupt, &[]).is_err());
}

#[test]
#[cfg(all(
    feature = "vmscript",
    feature = "scriptrun-python",
    not(any(feature = "without-dynlibs", feature = "without-int")),
    not(target_arch = "wasm32")
))]
fn wasm_rejects_transitive_nxbf_foreign_dynlib() {
    let scratch = Scratch::new();
    let leaf = scratch.file("Foreign.nxpp", "#scriptrun python Calculator\n\t#export fn Next() int;\n\tdef Next(): return 42\n#end\nexport fn Run() int {\n\treturn Calculator::Next();\n}\n");
    let leaf_path = scratch.0.join("Foreign.nxdynlb");
    let leaf_bytes = compile(&leaf, &leaf_path, &["--library", "--module", "demo/first"]);
    assert!(nxbf::decode(&leaf_bytes)
        .unwrap()
        .sections
        .contains_key(nxbf::FOREIGN));
    let middle = scratch.file(
        "Middle.nxpp",
        "@use demo::first\nexport fn Forward() int {\n\treturn first::Run();\n}\n",
    );
    let middle_path = scratch.0.join("Middle.nxdynlb");
    compile(
        &middle,
        &middle_path,
        &[
            "--library",
            "--module",
            "demo/middle",
            "--lib",
            leaf_path.to_str().unwrap(),
        ],
    );
    let main = scratch.file(
        "Main.nxpp",
        "@use demo::middle\nfn Main() {\n\tint n = middle::Forward();\n}\n",
    );
    let out = scratch.0.join("Main.nxb");
    let result = command()
        .args(["compile", "--target", "wasm32-unknown-unknown", "--lib"])
        .arg(&leaf_path)
        .arg("--lib")
        .arg(&middle_path)
        .arg("--out")
        .arg(&out)
        .arg(&main)
        .output()
        .unwrap();
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("demo/first: foreign binary sections")
            && error.contains("not supported for the WebAssembly target"),
        "{error}"
    );
    assert!(!out.exists());
}

#[test]
#[cfg(not(any(feature = "without-dynlibs", feature = "without-int")))]
fn static_libraries_are_checked_like_external_ones() {
    let scratch = Scratch::new();
    let math = scratch.file(
        "Math.nxpp",
        "export fn Answer() int {\n\treturn 42;\n}\nexport fn Other() int {\n\treturn 1;\n}\n",
    );
    let archive = scratch.0.join("math.nxa");
    let bytes = compile(
        &math,
        &archive,
        &["--static-library", "--module", "demo/math"],
    );
    assert_eq!(&bytes[..4], b"NXAR");
    let dynamic = scratch.0.join("math.nxdynlb");
    compile(&math, &dynamic, &["--library", "--module", "demo/math"]);
    let archive = archive.to_str().unwrap();
    let dynamic = dynamic.to_str().unwrap();
    let main = scratch.file(
        "Main.nxpp",
        "@use demo::math\nfn Main() {\n\tint n = math::Answer();\n}\n",
    );
    let app = compile(
        &main,
        &scratch.0.join("app.nxb"),
        &["--static-lib", archive],
    );
    let (_, contained) = nxbf::decode_with_libraries(&app).unwrap();
    assert_eq!(contained[0].0, "demo/math");
    assert_eq!(contained[0].1.functions.len(), 1);
    let refuse = |command: &str, options: &[&str], out: &str, expected: &str| {
        let output = command_with(command)
            .args(options)
            .arg("--out")
            .arg(scratch.0.join(out))
            .arg(&main)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let text = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(text.contains(expected), "{text}");
    };
    refuse(
        "compile",
        &["--static-lib", archive, "--lib", dynamic],
        "a.nxb",
        "duplicate",
    );
    refuse("compile", &["--static-lib", dynamic], "b.nxb", ".nxa");
    refuse("compile", &["--lib", archive], "c.nxb", ".nxdynlb");
    refuse(
        "compile",
        &["--lib", dynamic, "--disable-feature", "dynlibs"],
        "d.nxb",
        "dynlibs",
    );
    refuse(
        "compile",
        &["--static-library", "--library", "--module", "demo/x"],
        "e.nxa",
        "cannot be combined",
    );
    refuse("compile", &["--static-library"], "f.nxa", "--module");
    // A static library is no source.
    let output = command()
        .args(["compile", "--out"])
        .arg(scratch.0.join("g.nxb"))
        .arg(archive)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("--static-lib"));
    // A static library that uses another holds only itself, like an `.a` file in C.
    let user = scratch.file(
        "User.nxpp",
        "@use demo::math\nexport fn Twice() int {\n\treturn math::Answer() * 2;\n}\n",
    );
    let user_archive = scratch.0.join("user.nxa");
    compile(
        &user,
        &user_archive,
        &[
            "--static-library",
            "--module",
            "demo/user",
            "--static-lib",
            archive,
        ],
    );
    let (_, inner) = nexa::static_link::decode_archive(&fs::read(&user_archive).unwrap()).unwrap();
    assert!(nxbf::contained_libraries(&inner).unwrap().is_empty());
}

fn command_with(name: &str) -> Command {
    let mut command = command();
    command.arg(name);
    command
}
