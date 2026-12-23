//! Library exports, dependency closure and nominal type identity.

use nexa::{
    ui::Patch,
    vm::{Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};

/// Compiles `src` (`&str`) with optional library `identity` (`Option<&str>`), dependency bytes
/// `libs` (`&[(String, Vec<u8>)]`) and registry `r` (`&contracts::Registry`). Returns `Vec<u8>`
/// after checking binary round-trip equality.
fn build(
    src: &str,
    identity: Option<&str>,
    libs: &[(String, Vec<u8>)],
    r: &contracts::Registry,
) -> Vec<u8> {
    let m = compiler::compile_named(&[src], identity.is_some(), identity, libs, r).unwrap();
    let bytes = binary::encode(&m).unwrap();
    let mut expected = m.clone();
    expected.language = if expected.ui.is_some() {
        Language::Sharp
    } else {
        Language::PlusPlus
    };
    assert_eq!(binary::decode(&bytes).unwrap(), expected);
    bytes
}

/// Builds model and widget libraries in dependency order. Returns `(contracts::Registry,
/// Vec<(String, Vec<u8>)>)` for linking the fixtures.
fn fixtures() -> (contracts::Registry, Vec<(String, Vec<u8>)>) {
    let r = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let mut libs = vec![(
        "demo/models".into(),
        build(
            include_str!("fixtures/library-models.nxsh"),
            Some("demo/models"),
            &[],
            &r,
        ),
    )];
    let middle = build(
        include_str!("fixtures/library-widgets.nxsh"),
        Some("demo/widgets"),
        &libs,
        &r,
    );
    libs.push(("demo/widgets".into(), middle));
    (r, libs)
}

/// Collects string-valued set patches from `batch` (`&ui::Batch`) in patch order, returning
/// `Vec<String>`.
fn texts(batch: &ui::Batch) -> Vec<String> {
    batch
        .patches
        .iter()
        .filter_map(|p| {
            if let Patch::Set {
                value: Value::String(s),
                ..
            } = p
            {
                Some(s.to_string())
            } else {
                None
            }
        })
        .collect()
}

/// Finds node IDs whose label property equals `label` (`&str`) in `batch` (`&ui::Batch`),
/// returning `Vec<u64>` in patch order.
fn button(batch: &ui::Batch, label: &str) -> Vec<u64> {
    batch
        .patches
        .iter()
        .filter_map(|p| match p {
            Patch::Set {
                node,
                property,
                value: Value::String(s),
            } if *property == nexa::contracts::property_id("button", "text")
                && s.as_ref() == label =>
            {
                Some(*node)
            }
            _ => None,
        })
        .collect()
}

/// Checks linked exports, generic and interface calls, projected slots, independent component
/// timers and isolation of library state across VMs.
#[test]
fn exported_types_interfaces_generic_structs_and_components() {
    let (r, libs) = fixtures();
    let bytes = build(
        include_str!("fixtures/library-exports-app.nxsh"),
        None,
        &libs,
        &r,
    );
    let mut v = Vm::new_with_capabilities(
        Program::link_with_registry(&bytes, &libs, &r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    for entry in [
        "CheckExports",
        "CheckTransitively",
        "CheckInterface",
        "CheckConstraint",
    ] {
        assert_eq!(
            v.invoke(entry, &[]).unwrap(),
            Some(Value::Int(42)),
            "{entry}"
        );
    }
    v.mount().unwrap();
    let initial = v.take_patches();
    let t = texts(&initial);
    for expected in ["11", "21", "First slot", "Second slot", "Global: 0"] {
        assert!(t.iter().any(|s| s == expected), "missing {expected}");
    }
    let increments = button(&initial, "Increment");
    assert_eq!(increments.len(), 2);
    v.dispatch(
        initial.generation,
        increments[0],
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    let changed = v.take_patches();
    assert_eq!(texts(&changed), vec!["12"]);
    v.dispatch(
        changed.generation,
        button(&initial, "Global")[0],
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    let global = v.take_patches();
    assert_eq!(texts(&global), vec!["Global: 1", "Global: 1"]);
    v.advance_time(1000).unwrap();
    assert!(v.poll().unwrap().is_some());
    let first = texts(&v.take_patches());
    assert!(v.poll().unwrap().is_some());
    let second = texts(&v.take_patches());
    assert!(first.iter().chain(&second).any(|s| s == "13"));
    assert!(first.iter().chain(&second).any(|s| s == "22"));
    v.unmount().unwrap();
    v.take_patches();
    v.mount().unwrap();
    let reset = texts(&v.take_patches());
    assert!(reset.iter().any(|s| s == "11"));
    assert!(reset.iter().any(|s| s == "21"));
    let mut other = Vm::new_with_capabilities(
        Program::link_with_registry(&bytes, &libs, &r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    other.mount().unwrap();
    assert!(texts(&other.take_patches())
        .iter()
        .any(|s| s == "Global: 0"));
}

/// Checks that missing transitive libraries are rejected and that reversing the supplied
/// library order does not change successful execution.
#[test]
fn closure_is_transitive_and_independent_of_host_supply_order() {
    let (r, libs) = fixtures();
    let src = "@use widgets \"demo/widgets\"\nexport fn Evaluate() int {\n\treturn widgets::Answer();\n}\n";
    assert!(compiler::compile_with_registry(&[src], false, &libs[1..], &r).is_err());
    let app = build(src, None, &libs, &r);
    assert!(Program::link_with_registry(&app, &libs[1..], &r).is_err());
    // Link by declared identity and dependency edges, not by host array order.
    let mut reversed = libs.clone();
    reversed.reverse();
    let mut v = Vm::new(
        Program::link_with_registry(&app, &reversed, &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

/// Forges cyclic dependency metadata and checks rejection by both compilation and linking even
/// without function-level imports.
#[test]
fn cycles_rejected_at_compile_and_link_even_without_function_imports() {
    let r = contracts::Registry::default();
    let a = build(
        "export fn Value() int {\n\treturn 42;\n}\n",
        Some("a"),
        &[],
        &r,
    );
    let b = build(
        "export fn Value() int {\n\treturn 42;\n}\n",
        Some("b"),
        &[],
        &r,
    );
    let app = build(
        "@use a \"a\"\nexport fn Evaluate() int {\n\treturn a::Value();\n}\n",
        None,
        &[("a".into(), a.clone())],
        &r,
    );
    let mut a = binary::decode(&a).unwrap();
    let mut b = binary::decode(&b).unwrap();
    a.dependencies = vec!["b".into()];
    a.dependency_versions
        .insert("b".into(), nexa::LibraryVersion::INITIAL);
    b.dependencies = vec!["a".into()];
    b.dependency_versions
        .insert("a".into(), nexa::LibraryVersion::INITIAL);
    let cyclic = vec![
        ("a".into(), binary::encode(&a).unwrap()),
        ("b".into(), binary::encode(&b).unwrap()),
    ];
    assert!(compiler::compile(
        &["@use a \"a\"\nexport fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &cyclic
    )
    .unwrap_err()
    .contains("cyclic"));
    assert!(Program::link(&app, &cyclic)
        .err()
        .unwrap()
        .contains("cyclic"));
}

/// Rejects private exports, mismatched nominal types and altered type or component contracts
/// during compilation or linking.
#[test]
fn invalid_type_or_component_contracts_and_private_exports_rejected() {
    let (r, libs) = fixtures();
    for src in ["@use models \"demo/models\"\ncomponent Main() {\n\tviewnml {\n\t\t<models::Private/>\n\t}\n}\n", "@use models \"demo/models\"\nexport fn Evaluate() int {\n\tmodels::Box[int] b = models::Box[int](true);\n\treturn 0;\n}\n", "@use models \"demo/models\"\nstruct Pair {\n\tint a;\n\tint b;\n}\nexport fn Evaluate() int {\n\treturn models::Sum(Pair(20, 22));\n}\n"] {
        assert!(compiler::compile_with_registry(&[src], false, &libs, &r).is_err(), "accepted {src}");
    }
    let app = build("@use models \"demo/models\"\nexport fn Evaluate() int {\n\tmodels::Pair p = models::Pair(20, 22);\n\treturn p.a + p.b;\n}\n", None, &libs, &r);
    let mut altered = binary::decode(&libs[0].1).unwrap();
    let exported = altered
        .type_exports
        .iter_mut()
        .find(|t| t.name == "Pair")
        .unwrap();
    if let Type::Struct(n, _) = &exported.ty {
        exported.ty = Type::Struct(
            n.clone(),
            vec![("a".into(), Type::Int), ("b".into(), Type::Bool)].into(),
        );
    }
    let altered = vec![("demo/models".into(), binary::encode(&altered).unwrap())];
    assert!(Program::link_with_registry(&app, &altered, &r).is_err());
    let base = build(
        "export component Counter(int n) {\n\tviewnml {\n\t\t<text>{n}</text>\n\t}\n}\n",
        Some("widget"),
        &[],
        &r,
    );
    let app = build("@use widget \"widget\"\ncomponent Main() {\n\tviewnml {\n\t\t<widget::Counter n={42}/>\n\t}\n}\n", None, &[("widget".into(), base)], &r);
    let wrong = build(
        "export component Counter(string n) {\n\tviewnml {\n\t\t<text>{n}</text>\n\t}\n}\n",
        Some("widget"),
        &[],
        &r,
    );
    assert!(Program::link_with_registry(&app, &[("widget".into(), wrong)], &r).is_err());
}

/// Checks that equal-looking generic structs from distinct libraries retain different
/// identities and that comparable constraints are enforced.
#[test]
fn generic_structs_use_concrete_identity_and_checked_constraints() {
    let r = contracts::Registry::default();
    let a = build("export struct Box[T comparable] {\n\tT value;\n}\nexport fn Read(Box[int] x) int {\n\treturn x.value;\n}\n", Some("a"), &[], &r);
    let b = build("export struct Box[T comparable] {\n\tT value;\n}\nexport fn Read(Box[int] x) int {\n\treturn x.value;\n}\n", Some("b"), &[], &r);
    let libs = vec![("a".into(), a), ("b".into(), b)];
    let good = build(
        "@use a \"a\"\nexport fn Evaluate() int {\n\treturn a::Read(a::Box[int](42));\n}\n",
        None,
        &libs,
        &r,
    );
    let mut v = Vm::new(Program::link(&good, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    for src in ["@use a \"a\"\n@use b \"b\"\nexport fn Evaluate() int {\n\treturn a::Read(b::Box[int](42));\n}\n", "@use a \"a\"\nexport fn Evaluate() {\n\ta::Box[float64] x = a::Box[float64](1.0);\n}\n"] {
        assert!(compiler::compile(&[src], false, &libs).is_err(), "accepted {src}");
    }
}

/// More than 127 independent dependencies fit within the existing byte budget.
#[test]
fn linked_library_count_uses_byte_budget() {
    let r = contracts::Registry::default();
    let mut libs = Vec::new();
    let mut source = String::new();
    for i in 0..130 {
        let path = format!("lib/m{i}");
        let bytes = build(
            "export fn Answer() int {\n\treturn 42;\n}\n",
            Some(&path),
            &[],
            &r,
        );
        source.push_str(&format!("@use m{i} \"{path}\"\n"));
        libs.push((path, bytes));
    }
    source.push_str("export fn Evaluate() int {\n\treturn m129::Answer();\n}\n");
    let app = build(&source, None, &libs, &r);
    assert_eq!(binary::decode(&app).unwrap().dependencies.len(), 130);
    let mut vm = Vm::new(
        Program::link_with_registry(&app, &libs, &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

/// Deep acyclic library graphs use iterative traversal; cycles remain forbidden.
#[test]
fn dependency_traversal_handles_deep_graph() {
    let mut root = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    root.dependencies = vec!["m0".into()];
    root.dependency_versions
        .insert("m0".into(), nexa::LibraryVersion::INITIAL);
    let base = compiler::compile_named(
        &["export fn Answer() int {\n\treturn 42;\n}\n"],
        true,
        Some("m127"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    let mut libs = std::collections::BTreeMap::new();
    for i in 0..127 {
        let mut m = base.clone();
        m.identity = Some(format!("m{i}"));
        if i < 126 {
            m.dependencies = vec![format!("m{}", i + 1)];
            m.dependency_versions
                .insert(format!("m{}", i + 1), nexa::LibraryVersion::INITIAL);
        }
        libs.insert(format!("m{i}"), m);
    }
    assert_eq!(linker::dependency_order(&root, &libs).unwrap().len(), 127);
    libs.get_mut("m126").unwrap().dependencies = vec!["m127".into()];
    libs.get_mut("m126")
        .unwrap()
        .dependency_versions
        .insert("m127".into(), nexa::LibraryVersion::INITIAL);
    libs.insert("m127".into(), base);
    assert_eq!(linker::dependency_order(&root, &libs).unwrap().len(), 128);
    libs.get_mut("m127").unwrap().dependencies = vec!["m0".into()];
    libs.get_mut("m127")
        .unwrap()
        .dependency_versions
        .insert("m0".into(), nexa::LibraryVersion::INITIAL);
    assert!(linker::dependency_order(&root, &libs)
        .unwrap_err()
        .contains("cyclic library dependency"));
}

/// The minimum release must be satisfied on every edge, including an already
/// visited dependency shared by two other libraries.
#[test]
fn library_versions_checked_on_every_dependency_edge() {
    let r = contracts::Registry::default();
    let mut leaf = binary::decode(&build(
        "export fn Answer() int {\n\treturn 42;\n}\n",
        Some("leaf"),
        &[],
        &r,
    ))
    .unwrap();
    leaf.library_version = Some("1.2.0".parse().unwrap());
    let old = vec![("leaf".into(), binary::encode(&leaf).unwrap())];
    let left = build(
        "@use leaf \"leaf\"\nexport fn Answer() int {\n\treturn leaf::Answer();\n}\n",
        Some("left"),
        &old,
        &r,
    );
    leaf.library_version = Some("1.4.0".parse().unwrap());
    let current = vec![("leaf".into(), binary::encode(&leaf).unwrap())];
    let right = build(
        "@use leaf \"leaf\"\nexport fn Answer() int {\n\treturn leaf::Answer();\n}\n",
        Some("right"),
        &current,
        &r,
    );
    let mut libs = vec![
        current[0].clone(),
        ("left".into(), left),
        ("right".into(), right),
    ];
    let src = "@use left \"left\"\n@use right \"right\"\nexport fn Evaluate() int {\n\treturn left::Answer() + right::Answer();\n}\n";
    let app = build(src, None, &libs, &r);
    for (version, compatible) in [
        ("1.4.0", true),
        ("1.5.0", true),
        ("1.2.0", false),
        ("2.0.0", false),
    ] {
        leaf.library_version = Some(version.parse().unwrap());
        libs[0].1 = binary::encode(&leaf).unwrap();
        if compatible {
            let mut vm = Vm::new(Program::link(&app, &libs).unwrap(), Limits::default()).unwrap();
            assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(84)));
        } else {
            let err = Program::link(&app, &libs).err().unwrap();
            assert!(err.contains("library version mismatch: leaf"), "{err}");
            assert!(compiler::compile(&[src], false, &libs)
                .unwrap_err()
                .contains("library version mismatch: leaf"));
        }
    }
}

/// Compiles the NX# library `src` as `identity` with an optional release `version`.
fn library(
    src: &str,
    identity: &str,
    r: &contracts::Registry,
    version: Option<LibraryVersion>,
) -> Result<Module> {
    nexa_compiler::compiler::compile_versioned_for_language(
        &[src],
        true,
        Some(identity),
        &[],
        r,
        Language::Sharp,
        version,
    )
}

/// A new default export must not silently redirect previously compiled callers.
#[test]
fn exact_function_versions_and_default_exports() {
    let r = contracts::Registry::default();
    let old_lib = build(
        "export fn Answer() int {\n\treturn 42;\n}\n",
        Some("math"),
        &[],
        &r,
    );
    let src = "@use math \"math\"\nexport fn Evaluate() int {\n\treturn math::Answer();\n}\n";
    let old_app = build(src, None, &[("math".into(), old_lib)], &r);
    let mut updated = library(
        "[version Answer@1.0]\nexport fn AnswerOld() int {\n\treturn 42;\n}\n[version Answer@2.0 default]\nexport fn Answer() int {\n\treturn 84;\n}\n",
        "math",
        &r,
        Some("1.1.0".parse().unwrap()),
    )
    .unwrap();
    let v2 = SymbolVersion { major: 2, minor: 0 };
    let bytes = binary::encode(&updated).unwrap();
    let (_, _, metadata) = binary::read_linking_metadata(&bytes).unwrap();
    assert_eq!(metadata.function_exports, updated.function_exports);
    let mut expected = updated.clone();
    expected.language = Language::PlusPlus;
    assert_eq!(binary::decode(&bytes).unwrap(), expected);
    let mut libs = vec![("math".into(), bytes)];
    let new_app = build(src, None, &libs, &r);
    assert_eq!(
        binary::decode(&old_app).unwrap().imports[0].symbol_version,
        Some(SymbolVersion::INITIAL)
    );
    assert_eq!(
        binary::decode(&new_app).unwrap().imports[0].symbol_version,
        Some(v2)
    );
    for (app, value) in [(&old_app, 42), (&new_app, 84)] {
        let mut vm = Vm::new(Program::link(app, &libs).unwrap(), Limits::default()).unwrap();
        assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(value)));
    }
    // Reject duplicate versions/defaults and a false advertised signature.
    let mut bad = updated.clone();
    bad.function_exports[0].default = true;
    bad.function_exports[1].default = true;
    assert!(verifier::verify(&bad)
        .unwrap_err()
        .contains("export version/default"));
    let mut bad = updated.clone();
    bad.function_exports[0].signature.result = Some(Type::Bool);
    assert!(verifier::verify(&bad)
        .unwrap_err()
        .contains("export target contract"));
    let mut bad = updated.clone();
    bad.function_exports[0].version = bad.function_exports[1].version;
    assert!(verifier::verify(&bad)
        .unwrap_err()
        .contains("export version/default"));
    // A provider with only the new version is not compatible with old callers.
    let old_id = updated
        .function_exports
        .iter()
        .find(|e| e.version == SymbolVersion::INITIAL)
        .unwrap()
        .target;
    updated
        .function_exports
        .retain(|e| e.version != SymbolVersion::INITIAL);
    updated.functions.retain(|f| f.id != old_id);
    libs[0].1 = binary::encode(&updated).unwrap();
    let err = Program::link(&old_app, &libs).err().unwrap();
    assert!(err.contains("math.Answer@1.0"), "{err}");
    assert!(Program::link(&new_app, &libs).is_ok());
}

/// Version numbers are additional requirements, even when type and component
/// contracts have otherwise identical layouts.
#[test]
fn type_and_component_versions_are_exact() {
    let r = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let pair = "export struct Pair {\n\tint a;\n\tint b;\n}\n";
    let counter = "export component Counter(int n) {\n\tviewnml {\n\t\t<text>{n}</text>\n\t}\n}\n";
    let src = format!("{pair}{counter}");
    let mut libs = vec![("widget".into(), build(&src, Some("widget"), &[], &r))];
    let source = "@use widget \"widget\"\ncomponent Main() {\n\tviewnml {\n\t\t<widget::Counter n={42}/>\n\t}\n}\n";
    let app = build(source, None, &libs, &r);
    let compile =
        |src: String| binary::encode(&library(&src, "widget", &r, None).unwrap()).unwrap();
    libs[0].1 = compile(format!("[version 2.0]\n{pair}{counter}"));
    assert!(Program::link_with_registry(&app, &libs, &r)
        .err()
        .unwrap()
        .contains("type contract mismatch"));
    libs[0].1 = compile(format!("{pair}[version 2.0]\n{counter}"));
    assert!(Program::link_with_registry(&app, &libs, &r)
        .err()
        .unwrap()
        .contains("missing exported component"));
    let fresh = build(source, None, &libs, &r);
    assert!(Program::link_with_registry(&fresh, &libs, &r).is_ok());
}

/// `[version ...]` lines are checked in the source; a wrong one stops compilation.
#[test]
fn version_lines_in_source() {
    let r = contracts::Registry::default();
    let old = "export fn Old() int {\n\treturn 1;\n}\n";
    let new = "export fn New() int {\n\treturn 2;\n}\n";
    let other = "export fn Other() int {\n\treturn 3;\n}\n";
    let private = "fn Private() int {\n\treturn 4;\n}\n";
    for (source, error) in [
        (
            format!("[version Answer@1.0]\n{private}"),
            "above an exported declaration",
        ),
        (format!("[version Answer@1.0.0]\n{old}"), "expected `]`"),
        (format!("[version Answer@01.0]\n{old}"), "invalid version"),
        (
            format!("[version Answer@18446744073709551616.0]\n{old}"),
            "invalid version",
        ),
        (format!("[version Answer@1.0 typo]\n{old}"), "expected `]`"),
        (
            format!("[version Answer@1.0]\n{old}[version Answer@1.0 default]\n{new}"),
            "exported twice",
        ),
        (
            format!("[version Answer@1.0 default]\n{old}[version Answer@2.0 default]\n{new}"),
            "exactly one",
        ),
        (
            format!("[version Answer@1.0]\n{old}[version Answer@2.0]\n{new}"),
            "exactly one",
        ),
        (
            format!("[version Other@2.0]\n{old}{other}"),
            "without [version]",
        ),
        (format!("[version Answer@1.0]\n\n{old}"), "directly above"),
        (
            format!("[version 1.0]\n[version 2.0]\n{old}"),
            "only one [version]",
        ),
        (
            format!("[variants Old]\n{old}"),
            "[variants] belongs above an exported interface",
        ),
        (format!("[release 1.0]\n{old}"), "expected [version ...]"),
        (
            format!("{old}[version 2.0]\n"),
            "above an exported declaration",
        ),
    ] {
        let err = library(&source, "math", &r, None).err().unwrap_or_default();
        assert!(err.contains(error), "{source}: {err}");
    }
    let app = compiler::compile_named(&[&format!("[version 2.0]\n{old}")], false, None, &[], &r);
    assert!(app.err().unwrap().contains("only valid in libraries"));
    let lib = library(
        &format!("[version Answer@1.0]\n{old}[version Answer@2.0 default]\n{new}{other}"),
        "math",
        &r,
        None,
    )
    .unwrap();
    assert!(lib.default_function_export("Old").is_none());
    assert!(lib.default_function_export("New").is_none());
    assert_eq!(
        lib.default_function_export("Other").unwrap().version,
        SymbolVersion::INITIAL
    );
    assert_eq!(
        lib.default_function_export("Answer").unwrap().version,
        SymbolVersion { major: 2, minor: 0 }
    );
    let single = library(&format!("[version 3.1]\n{old}"), "math", &r, None).unwrap();
    let export = single.default_function_export("Old").unwrap();
    assert_eq!(export.version, SymbolVersion { major: 3, minor: 1 });
    assert_eq!(
        nexa_compiler::compiler::formatter::format(&format!("[version Answer@2.0 default]\n{old}"))
            .unwrap(),
        format!("[version Answer@2.0 default]\n{old}")
    );
}

/// The two public versions retain separate nominal identities and component IDs.
/// Changing the default must not invalidate an old application's exact contracts.
#[test]
fn multiple_type_interface_and_component_versions_coexist() {
    let r = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let old = r#"export struct Meter {
	int value;
}
export fn Meter::Read(self) int {
	return self.value;
}
export interface Reader {
	Read() int;
}
export component Counter(int n) {
	viewnml {
		<text>{n}</text>
	}
}
"#;
    let updated = r#"[version Meter@1.0]
export struct MeterOld {
	int value;
}
export fn MeterOld::Read(self) int {
	return self.value;
}
[version Meter@2.0 default]
export struct MeterNew {
	int value;
	int extra;
}
export fn MeterNew::Read(self) int {
	return self.value + self.extra;
}
[version Reader@1.0]
[variants MeterOld]
export interface ReaderOld {
	Read() int;
}
[version Reader@2.0 default]
[variants MeterNew]
export interface ReaderNew {
	Read() int;
}
[version Counter@1.0]
export component CounterOld(int n) {
	viewnml {
		<text>{n}</text>
	}
}
[version Counter@2.0 default]
export component CounterNew(int n, int extra) {
	viewnml {
		<text>{n}</text>
	}
}
"#;
    assert_eq!(
        nexa_compiler::compiler::formatter::format(updated).unwrap(),
        updated
    );
    let mut libs = vec![("widget".into(), build(old, Some("widget"), &[], &r))];
    let old_source = r#"@use widget "widget"
export fn Evaluate() int {
	widget::Reader v = widget::Reader(widget::Meter(42));
	return v.Read();
}
component Main() {
	viewnml {
		<widget::Counter n={42}/>
	}
}
"#;
    let old_app = build(old_source, None, &libs, &r);
    let lib = library(
        updated,
        "widget",
        &r,
        Some(LibraryVersion {
            major: 1,
            minor: 1,
            patch: 0,
        }),
    )
    .unwrap();
    assert_eq!(lib.type_exports.len(), 4);
    for name in ["Meter", "Reader"] {
        let versions: Vec<_> = lib.type_exports.iter().filter(|e| e.name == name).collect();
        assert_eq!(versions.len(), 2);
        assert_ne!(versions[0].ty, versions[1].ty);
        assert_eq!(versions.iter().filter(|e| e.default).count(), 1);
    }
    let components = &lib.ui.as_ref().unwrap().components;
    assert_eq!(components.len(), 2);
    assert_ne!(components[0].id, components[1].id);
    assert!(components.iter().all(|c| c.name == "Counter"));
    libs[0].1 = binary::encode(&lib).unwrap();
    assert_eq!(binary::decode(&libs[0].1).unwrap(), lib);
    let new_source = r#"@use widget "widget"
export fn Evaluate() int {
	widget::Reader v = widget::Reader(widget::Meter(20, 22));
	return v.Read();
}
component Main() {
	viewnml {
		<widget::Counter n={42} extra={1}/>
	}
}
"#;
    let new_app = build(new_source, None, &libs, &r);
    for bytes in [&old_app, &new_app] {
        let mut vm = Vm::new_with_capabilities(
            Program::link_with_registry(bytes, &libs, &r).unwrap(),
            Limits::default(),
            nexa::vm::HostCapabilities {
                ui_enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
        vm.mount().unwrap();
        assert!(texts(&vm.take_patches()).contains(&"42".to_owned()));
    }
    assert!(compiler::compile_with_registry(&[old_source], false, &libs, &r).is_err());
}

#[test]
fn version_lines_reject_invalid_type_and_component_bindings() {
    let r = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let first = "export struct First {\n\tint value;\n}\n";
    let second = "export struct Second {\n\tint value;\n}\n";
    let one = "export component One() {\n\tviewnml {\n\t\t<text>one</text>\n\t}\n}\n";
    let two = "export component Two() {\n\tviewnml {\n\t\t<text>two</text>\n\t}\n}\n";
    let reader = "export interface Reader {\n\tRead() int;\n}\n";
    for source in [
        format!("[version Item@1.0 default]\n{first}[version Item@1.0]\n{second}"),
        format!("[version Item@1.0 default]\n{first}[version Item@2.0 default]\n{second}"),
        "[version Item@1.0]\nstruct Private {\n\tint value;\n}\n".to_string(),
        format!("[version Second@1.0]\n{first}{second}"),
        format!("[version Item@1.0 default]\n{one}[version Item@1.0]\n{two}"),
        format!("[version Item@1.0 default]\n{one}[version Item@2.0 default]\n{two}"),
        format!("[variants First]\n{first}"),
        format!("[variants Missing]\n{reader}"),
    ] {
        assert!(
            library(&source, "widget", &r, None).is_err(),
            "accepted {source}"
        );
    }
}

/// Libraries must declare their canonical identity even when they have only functions.
#[test]
fn anonymous_libraries_are_rejected() {
    let r = contracts::Registry::default();
    let source = "export fn Answer() int {\n\treturn 42;\n}\n";
    assert!(compiler::compile_named(&[source], true, None, &[], &r)
        .unwrap_err()
        .contains("module identity"));
    let mut library = compiler::compile_named(&[source], true, Some("math"), &[], &r).unwrap();
    let named = binary::encode(&library).unwrap();
    let root = compiler::compile(
        &["@use math \"math\"\nexport fn Evaluate() int {\n\treturn math::Answer();\n}\n"],
        false,
        &[("math".into(), named.clone())],
    )
    .unwrap();
    let app = binary::encode(&root).unwrap();
    library.identity = None;
    assert!(verifier::verify(&library)
        .unwrap_err()
        .contains("invalid library identity"));
    assert!(binary::encode(&library).is_err());
    let graph = [("math".into(), library)].into_iter().collect();
    assert!(linker::dependency_order(&root, &graph)
        .unwrap_err()
        .contains("invalid library identity"));

    // Produce a structurally valid .link section with its identity omitted.
    let (start, len) = common::section_offset(&named, binary::nxbf::LINK);
    let mut payload = named[start..start + len].to_vec();
    let (table_len, prefix) = common::small_uint(&payload);
    let identity = prefix + table_len;
    assert_eq!(payload[identity], 1);
    let (size, width) = common::small_uint(&payload[identity + 1..]);
    payload[identity] = 0;
    drop(payload.drain(identity + 1..identity + 1 + width + size));
    let anonymous = common::replace_section(&named, binary::nxbf::LINK, &payload);
    assert!(binary::read_linking_metadata(&anonymous)
        .unwrap_err()
        .contains("invalid library identity"));
    assert!(binary::decode(&anonymous)
        .unwrap_err()
        .contains("invalid library identity"));
    let libs = [("math".into(), anonymous)];
    assert!(compiler::compile(
        &["export fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &libs
    )
    .unwrap_err()
    .contains("invalid library identity"));
    assert!(Program::link(&app, &libs)
        .err()
        .unwrap()
        .contains("invalid library identity"));
}
