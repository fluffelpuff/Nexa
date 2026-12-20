//! Source language markers, profile restrictions and dependency compatibility.

use nexa::{
    linker::Program,
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

/// Parses the embedded logic contract and returns a `contracts::Registry`.
fn registry() -> contracts::Registry {
    contracts::parse(include_str!("fixtures/logic.rows")).unwrap()
}

/// Compiles `s` (`&str`) using the `library` (`bool`) flag, `libs` (`&[(String, Vec<u8>)]`) and
/// `reg` (`&contracts::Registry`), returning a `Module`.
fn build(s: &str, library: bool, libs: &[(String, Vec<u8>)], reg: &contracts::Registry) -> Module {
    compiler::compile_named(&[s], library, library.then_some("fixture"), libs, reg).unwrap()
}

/// Checks that an NX# application has exactly one root view across its source files rather
/// than requiring one in each file.
#[test]
fn sharp_requires_one_application_view_but_not_one_per_file() {
    let r = registry();
    for source in [
        "fn Main() int {\n\treturn 42;\n}\n",
        "export fn Work() int {\n\treturn 42;\n}\n",
        "component Child() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
        "component Main() {}\n",
        "component Main(int n) {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
        "component Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\ncomponent Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
        "fn Main() {}\ncomponent Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
    ] {
        assert!(compiler::compile_with_registry(&[source], false, &[], &r).is_err(), "accepted {source}");
    }
    let m = compiler::compile_with_registry(
        &[
            "export fn Work() int {\n\treturn 42;\n}\n",
            "struct User {\n\tint age;\n}\n",
            "component Child() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
            "component Main() {\n\tviewnml {\n\t\t<Child/>\n\t}\n}\n",
        ],
        false,
        &[],
        &r,
    )
    .unwrap();
    assert!(m.functions.iter().all(|f| f.name != "Main"));
    let b = binary::encode(&m).unwrap();
    let mut vm = Vm::new_with_capabilities(
        Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    vm.mount().unwrap();
    assert!(vm.mounted());
    assert!(vm
        .take_patches()
        .patches
        .iter()
        .any(|p| matches!(p, ui::Patch::Create { .. })));
    assert_eq!(vm.invoke("Work", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.invoke("Main", &[]).is_err());
    let minimal = build(
        "component Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
        false,
        &[],
        &r,
    );
    assert!(minimal.functions.is_empty());
    let b = binary::encode(&minimal).unwrap();
    Vm::new_with_capabilities(
        Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap()
    .mount()
    .unwrap();
}

/// Checks the compiler's UI flag and rejects inconsistent or unsupported flags.
#[test]
fn compiler_emits_sharp_and_marker_is_validated() {
    let r = registry();
    let m = build(
        "component Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
        false,
        &[],
        &r,
    );
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(m.language, Language::Sharp);
    assert_eq!(&bytes[..5], b"NXBF\x02");
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    assert!(Program::link_as(&bytes, &[], &r, Language::PlusPlus)
        .err()
        .unwrap()
        .contains("profile mismatch"));
    assert!(Program::link_as(&bytes, &[], &r, Language::Sharp).is_ok());
    for tag in [0, 1, 4, 255] {
        let mut raw = bytes.clone();
        raw[4] = tag;
        assert!(binary::decode(&raw).is_err());
    }
    let mut no_view = m.clone();
    no_view.ui = None;
    assert!(verifier::verify(&no_view)
        .unwrap_err()
        .contains("requires a root view"));
    let mut empty = m.clone();
    empty.ui.as_mut().unwrap().nodes.clear();
    assert!(binary::encode(&empty).is_err());
    let mut fake = m;
    fake.functions.push(Function {
        id: Id::symbol("function", "Main"),
        name: "Main".into(),
        exported: true,
        owner: None,
        asynchronous: false,
        signature: Signature {
            args: vec![],
            result: None,
        },
        locals: vec![],
        code: vec![Op::Return],
    });
    assert!(verifier::verify(&fake).is_err());
}

/// Checks that viewless libraries are valid but cannot become executable NX# applications by
/// forging the library flag.
#[test]
fn library_without_view_is_valid_but_forged_application_is_not() {
    let r = registry();
    let lib = build("export fn Answer() int {\n\treturn 42;\n}\n", true, &[], &r);
    assert!(lib.ui.is_none());
    let bytes = binary::encode(&lib).unwrap();
    assert!(binary::decode(&bytes).is_ok());
    assert!(Program::link_with_registry(&bytes, &[], &r).is_err());
    let mut forged = bytes;
    // untrusted binary: flip library flag to app
    forged[4] &= !binary::nxbf::IS_DYNLIB;
    assert!(binary::decode(&forged).is_err());
    assert!(Program::link_with_registry(&forged, &[], &r).is_err());
    let lib = build(
        "export component Child() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
        true,
        &[],
        &r,
    );
    assert!(lib.ui.as_ref().unwrap().nodes.is_empty());
    assert!(binary::encode(&lib).is_ok());
    let mut forged = binary::encode(&lib).unwrap();
    forged[4] &= !binary::nxbf::IS_DYNLIB;
    assert!(binary::decode(&forged).is_err());
}

/// Checks that decoding and independent verification reject UI metadata in the pure language
/// profile.
#[test]
fn pure_profile_cannot_load_ui_even_if_source_marker_is_forged() {
    let r = registry();
    let m = build(
        "component Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
        false,
        &[],
        &r,
    );
    let mut raw = binary::encode(&m).unwrap();
    raw[4] &= !binary::nxbf::HAS_UI;
    assert!(binary::decode(&raw).unwrap_err().contains("UI flag"));
    let mut pure = m;
    pure.language = Language::PlusPlus;
    assert!(verifier::verify(&pure).is_err());
}

/// Checks transitive pure-profile dependency restrictions and prevents mounting a pure VM while
/// permitting an NX# application to use pure libraries.
#[test]
fn pure_profile_enforced_on_vm_and_library_graph() {
    let r = registry();
    let mut lib = compiler::compile_named(
        &["export fn Answer() int {\n\treturn 42;\n}\n"],
        true,
        Some("leaf"),
        &[],
        &r,
    )
    .unwrap();
    let ui_lib = compiler::compile_named(&["export fn Answer() int {\n\treturn 42;\n}\nexport component Leaf() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n"], true, Some("leaf"), &[], &r).unwrap();
    let sharp_lib = vec![("leaf".into(), binary::encode(&ui_lib).unwrap())];
    let mut mid = compiler::compile_named(
        &["@use leaf \"leaf\"\nexport fn Answer() int {\n\treturn leaf::Answer();\n}\n"],
        true,
        Some("mid"),
        &sharp_lib,
        &r,
    )
    .unwrap();
    let ui_mid = compiler::compile_named(&["@use leaf \"leaf\"\nexport fn Answer() int {\n\treturn leaf::Answer();\n}\nexport component Middle() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n"], true, Some("mid"), &sharp_lib, &r).unwrap();
    let mut libs = sharp_lib.clone();
    libs.push(("mid".into(), binary::encode(&ui_mid).unwrap()));
    // Forge the root profile deliberately to exercise independent link-time enforcement.
    let mut root = build("@use mid \"mid\"\nexport fn Main() {}\nexport fn Work() int {\n\treturn mid::Answer();\n}\n", true, &libs, &r);
    root.library = false;
    root.identity = None;
    root.library_version = None;
    root.function_exports.clear();
    root.language = Language::PlusPlus;
    let pure = binary::encode(&root).unwrap();
    assert!(Program::link(&pure, &libs)
        .err()
        .unwrap()
        .contains("cannot depend"));
    mid.language = Language::PlusPlus;
    libs[1].1 = binary::encode(&mid).unwrap();
    assert!(Program::link(&pure, &libs)
        .err()
        .unwrap()
        .contains("cannot depend"));
    lib.language = Language::PlusPlus;
    libs[0].1 = binary::encode(&lib).unwrap();
    let mut vm = Vm::new_with_capabilities(
        Program::link(&pure, &libs).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
    assert_eq!(vm.invoke("Work", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.mount().unwrap_err().contains("cannot mount"));
    let sharp = build("@use mid \"mid\"\nexport fn Work() int {\n\treturn mid::Answer();\n}\ncomponent Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n", false, &libs, &r);
    let mut vm = Vm::new_with_capabilities(
        Program::link_with_registry(&binary::encode(&sharp).unwrap(), &libs, &r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    vm.mount().unwrap();
    vm.take_patches();
    assert_eq!(vm.invoke("Work", &[]).unwrap(), Some(Value::Int(42)));
}

/// Checks public language names independently of their stable host ABI profile tags.
///
/// # Panics
///
/// Panics if a display name changes or a profile no longer round-trips its wire tag.
#[test]
fn public_language_names_preserve_wire_tags() {
    for (profile, tag, name) in [
        (Language::Sharp, 0x53u8, "NX#"),
        (Language::PlusPlus, 0x2bu8, "NX++"),
    ] {
        assert_eq!(profile.name(), name);
        assert_eq!(profile as u8, tag);
        assert_eq!(Language::from_byte(tag).unwrap(), profile);
    }
}

#[test]
fn plus_plus_compiles_logic_without_ui() {
    let r = registry();
    let m = compiler::compile_named_for_language(&[
        "@use collections \"std/collections\"\nfn Main() {\n\tCalculate();\n}\nexport fn Calculate() int {\n\treturn Add(collections::Sum(int[]{10, 10}), 22);\n}\n",
        "fn Add(int a, int b) int {\n\treturn a + b;\n}\n",
    ], false, None, &[], &r, Language::PlusPlus).unwrap();
    assert_eq!(m.language, Language::PlusPlus);
    assert!(m.ui.is_none());
    let main = m.functions.iter().find(|f| f.name == "Main").unwrap();
    assert!(main.exported);
    assert!(main.signature.args.is_empty());
    assert!(main.signature.result.is_none());
    assert!(m.functions.iter().all(|f| f.owner.is_none()));
    let b = binary::encode(&m).unwrap();
    assert_eq!(&b[..5], b"NXBF\x00");
    let mut vm = Vm::new(
        Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
    assert_eq!(vm.invoke("Calculate", &[]).unwrap(), Some(Value::Int(42)));
}

#[test]
fn plus_plus_source_rejects_ui_and_invalid_entry() {
    let r = registry();
    for source in [
        "fn Work() int {\n\treturn 42;\n}\n",
        "fn Main(int n) int {\n\treturn n;\n}\n",
        "fn Main(int n) {}\n",
        "fn Main[T numeric]() int {\n\treturn 42;\n}\n",
        "fn Main[T numeric]() {}",
        "fn Main() int {\n\treturn 42;\n}\n",
        "fn Main() string {\n\treturn \"hello\";\n}\n",
        "fn Main() {\n\treturn 42;\n}\n",
        "fn Main() {}\nfn Main() {}\n",
        "fn Main() {}\ncomponent Child() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
        "fn Main() {\n\temit Click();\n}\n",
        "component Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
    ] {
        assert!(
            compiler::compile_named_for_language(
                &[source],
                false,
                None,
                &[],
                &r,
                Language::PlusPlus
            )
            .is_err(),
            "accepted {source}"
        );
    }
    assert!(compiler::compile_named_for_language(
        &["export component Child() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n"],
        true,
        Some("fixture"),
        &[],
        &r,
        Language::PlusPlus
    )
    .is_err());
    assert!(compiler::compile_named_for_language(
        &["fn Main() {}"],
        false,
        None,
        &[],
        &r,
        Language::PlusPlus
    )
    .is_ok());
}

#[test]
fn plus_plus_verifier_rejects_main_result_independently_of_compiler() {
    let r = registry();
    let mut m = compiler::compile_named_for_language(
        &["fn Main() {}"],
        false,
        None,
        &[],
        &r,
        Language::PlusPlus,
    )
    .unwrap();
    let main = m.functions.iter_mut().find(|f| f.name == "Main").unwrap();
    main.signature.result = Some(Type::Int);
    main.code = vec![Op::Const(Value::Int(42)), Op::Return];
    assert!(verifier::verify(&m)
        .unwrap_err()
        .contains("Main without result"));
    assert!(binary::encode(&m).is_err());
}

#[test]
fn plus_plus_libraries_share_existing_imports_and_profile_checks() {
    let r = registry();
    let source = "export fn Answer() int {\n\treturn 42;\n}\n";
    let lib = compiler::compile_named_for_language(
        &[source],
        true,
        Some("demo/logic"),
        &[],
        &r,
        Language::PlusPlus,
    )
    .unwrap();
    let libs = vec![("demo/logic".into(), binary::encode(&lib).unwrap())];
    let app = "@use logic \"demo/logic\"\nfn Main() {\n\tWork();\n}\nexport fn Work() int {\n\treturn logic::Answer();\n}\n";
    let root =
        compiler::compile_named_for_language(&[app], false, None, &libs, &r, Language::PlusPlus)
            .unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&binary::encode(&root).unwrap(), &libs, &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
    assert_eq!(vm.invoke("Work", &[]).unwrap(), Some(Value::Int(42)));
    let sharp = compiler::compile_named(
        &[
            source,
            "export component Child() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
        ],
        true,
        Some("demo/logic"),
        &[],
        &r,
    )
    .unwrap();
    let sharp_libs = vec![("demo/logic".into(), binary::encode(&sharp).unwrap())];
    assert!(compiler::compile_named_for_language(
        &[app],
        false,
        None,
        &sharp_libs,
        &r,
        Language::PlusPlus
    )
    .unwrap_err()
    .contains("cannot depend"));
    let sharp_root = build("@use logic \"demo/logic\"\nexport fn Work() int {\n\treturn logic::Answer();\n}\ncomponent Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n", false, &libs, &r);
    assert_eq!(sharp_root.language, Language::Sharp);
}

#[test]
fn grouped_imports_match_single_imports_in_both_profiles() {
    let r = registry();
    for (profile, entry) in [
        (Language::PlusPlus, "fn Main() {}"),
        (
            Language::Sharp,
            "component Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n",
        ),
    ] {
        let body = format!("{entry}\nexport fn Work() string {{\n\treturn conv::IntToString(collections::Sum(int[]{{20, 22}}));\n}}\n");
        let single =
            format!("@use collections \"std/collections\"\n@use conv \"std/convert\"\n{body}");
        let grouped = format!("@use(\n\t/** ordinary import **/\n\tcollections \"std/collections\",\n\tconv \"std/convert\",\n)\n{body}");
        let m =
            compiler::compile_named_for_language(&[single.as_str()], false, None, &[], &r, profile)
                .unwrap();
        let grouped_m = compiler::compile_named_for_language(
            &[grouped.as_str()],
            false,
            None,
            &[],
            &r,
            profile,
        )
        .unwrap();
        let bytes = binary::encode(&m).unwrap();
        assert_eq!(binary::encode(&grouped_m).unwrap(), bytes);
        let mut vm = Vm::new(
            Program::link_with_registry(&bytes, &[], &r).unwrap(),
            Limits::default(),
        )
        .unwrap();
        assert_eq!(
            vm.invoke("Work", &[]).unwrap(),
            Some(Value::text("42").unwrap())
        );
        for imports in [
            "@use(\n\tcollections \"std/collections\",\n", // missing closing parenthesis
            "@use(\n\tconv \"std/convert\",\n\tconv \"std/collections\",\n)\n", // conflicting alias
            "@use(\n\tconv \"std/convert\",\n\tother \"std/convert\",\n)\n", // duplicate path with distinct aliases
            "@use(\n\t_ \"std/convert\",\n)\n",                              // invalid alias
            "@use(\n\tconv 42,\n)\n",                                        // invalid path token
        ] {
            let source = format!("{imports}\n{entry}");
            assert!(
                compiler::compile_named_for_language(
                    &[source.as_str()],
                    false,
                    None,
                    &[],
                    &r,
                    profile
                )
                .is_err(),
                "accepted {source}"
            );
        }
        let legacy = format!("{entry}\nexport func Work() int {{\n\treturn 42;\n}}\n");
        assert!(compiler::compile_named_for_language(
            &[legacy.as_str()],
            false,
            None,
            &[],
            &r,
            profile
        )
        .is_err());
    }
}

#[test]
fn explicit_library_version_roundtrips_and_is_recorded_by_consumers() {
    let r = registry();
    let version: LibraryVersion = "1.2.3".parse().unwrap();
    assert_eq!(version.to_string(), "1.2.3");
    assert!("18446744073709551615.0.0".parse::<LibraryVersion>().is_ok());
    for invalid in [
        "1.2",
        "1.2.3.4",
        "1..3",
        "01.2.3",
        "+1.2.3",
        "1.2.3-beta",
        "18446744073709551616.0.0",
    ] {
        assert!(
            invalid.parse::<LibraryVersion>().is_err(),
            "accepted {invalid}"
        );
    }
    let source = "state int offset = 0;\nfn Main() {\n\toffset = 100;\n}\nexport fn Answer() int {\n\treturn 42 + offset;\n}\n";
    let lib = compiler::compile_versioned_for_language(
        &[source],
        true,
        Some("demo/logic"),
        &[],
        &r,
        Language::PlusPlus,
        Some(version),
    )
    .unwrap();
    assert_eq!(lib.library_version, Some(version));
    assert!(lib
        .functions
        .iter()
        .any(|f| f.name == "Main" && !f.exported));
    let bytes = binary::encode(&lib).unwrap();
    let (_, is_library, metadata) = binary::read_linking_metadata(&bytes).unwrap();
    assert!(is_library);
    assert_eq!(metadata.library_version, Some(version));
    assert_eq!(metadata.identity.as_deref(), Some("demo/logic"));
    assert_eq!(binary::decode(&bytes).unwrap(), lib);
    assert!(Program::link_with_registry(&bytes, &[], &r).is_err());
    let libs = vec![("demo/logic".into(), bytes)];
    let app = "@use logic \"demo/logic\"\nfn Main() {}\nexport fn Work() int {\n\treturn logic::Answer();\n}\n";
    let root =
        compiler::compile_named_for_language(&[app], false, None, &libs, &r, Language::PlusPlus)
            .unwrap();
    assert_eq!(root.library_version, None);
    assert_eq!(root.dependency_versions.get("demo/logic"), Some(&version));
    let mut vm = Vm::new(
        Program::link_with_registry(&binary::encode(&root).unwrap(), &libs, &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
    assert_eq!(vm.invoke("Work", &[]).unwrap(), Some(Value::Int(42)));
    assert!(compiler::compile_versioned_for_language(
        &[app],
        false,
        None,
        &libs,
        &r,
        Language::PlusPlus,
        Some(version)
    )
    .is_err());
}
