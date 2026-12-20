//! Core compilation, linking, execution and bytecode validation regressions.

use nexa::{
    vm::{Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};

/// Compiles `src` (`&[&str]`) in the selected `library` mode (`bool`) with named binary `libs`
/// (`&[(String, Vec<u8>)]`). Returns encoded `Vec<u8>`; panics on compilation or encoding failure.
fn build(src: &[&str], library: bool, libs: &[(String, Vec<u8>)]) -> Vec<u8> {
    binary::encode(
        &compiler::compile_named(
            src,
            library,
            library.then_some("math"),
            libs,
            &contracts::Registry::default(),
        )
        .unwrap(),
    )
    .unwrap()
}

/// Builds application source `src` (`&str`) and links it without libraries using `limits`
/// (`Limits`). Returns `Vm`; panics on setup errors.
fn vm(src: &str, limits: Limits) -> Vm {
    let app = build(&[src], false, &[]);
    Vm::new(Program::link(&app, &[]).unwrap(), limits).unwrap()
}

/// Links multiple sources to a library and checks independent application and library state across
/// two VMs, with private exports inaccessible.
#[test]
fn multi_file_dynamic_link_and_isolation() {
    let lib = build(&[include_str!("fixtures/math.nxsh")], true, &[]);
    let libs = vec![("math".into(), lib)];
    let app = build(
        &[
            include_str!("fixtures/main.nxsh"),
            include_str!("fixtures/helpers.nxsh"),
        ],
        false,
        &libs,
    );
    let mut a = Vm::new(Program::link(&app, &libs).unwrap(), Limits::default()).unwrap();
    let mut b = Vm::new(Program::link(&app, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(a.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    assert_eq!(a.invoke("Increment", &[]).unwrap(), Some(Value::Int(41)));
    assert_eq!(a.invoke("LibraryCalls", &[]).unwrap(), Some(Value::Int(1)));
    assert_eq!(b.invoke("LibraryCalls", &[]).unwrap(), Some(Value::Int(0)));
    assert_eq!(b.invoke("Increment", &[]).unwrap(), Some(Value::Int(1)));
    assert!(a.invoke("AddTwo", &[Value::Int(1)]).is_err());
}

/// Checks that short-circuit Boolean expressions avoid evaluating a division-by-zero operand.
#[test]
fn conditional_and_short_circuit() {
    let mut v = vm("export fn Evaluate() int {\n\tif false && (1 / 0 == 0) {\n\t\treturn 1;\n\t} else {\n\t\tif true || (1 / 0 == 0) {\n\t\t\treturn 42;\n\t\t}\n\t\treturn 0;\n\t}\n}\n", Limits::default());
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

/// Mutates state before a division fault and requires the original value to remain visible
/// afterward.
#[test]
fn rollback_on_fault() {
    let mut v = vm("state int n = 2;\nexport fn Evaluate() int {\n\tn = 9;\n\treturn 1 / 0;\n}\nexport fn Read() int {\n\treturn n;\n}\n", Limits::default());
    assert!(v.invoke("Evaluate", &[]).is_err());
    assert_eq!(v.invoke("Read", &[]).unwrap(), Some(Value::Int(2)));
}

/// Recursive guest calls use the instruction quantum instead of a separate depth cap.
#[test]
fn call_limits() {
    let src = "export fn Evaluate() int {\n\treturn Recur();\n}\nfn Recur() int {\n\treturn Recur();\n}\n";
    let mut v = vm(
        src,
        Limits {
            fuel: 100,
            ..Limits::default()
        },
    );
    assert!(v.invoke("Evaluate", &[]).unwrap_err().contains("paused"));
}

/// Nested guest calls use task memory and the instruction quantum.
#[test]
fn nested_calls_have_no_separate_depth_cap() {
    let source = "export fn Evaluate() int {\n\treturn Recur(96);\n}\nfn Recur(int n) int {\n\tif n == 0 {\n\t\treturn 1;\n\t}\n\treturn Recur(n - 1);\n}\n";
    let mut vm = vm(source, Limits::default());
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(1)));
}

/// Rejects every truncated prefix, trailing data and incompatible header or flag bytes.
#[test]
fn malformed_binaries() {
    let bytes = build(
        &["export fn Evaluate() int {\n\treturn 1;\n}\n"],
        false,
        &[],
    );
    for n in 0..bytes.len() {
        assert!(binary::decode(&bytes[..n]).is_err());
    }
    let mut b = bytes.clone();
    b.push(0);
    assert!(binary::decode(&b).is_err());
    let mut b = bytes.clone();
    b[4] = 99;
    assert!(binary::decode(&b).is_err());
    let mut b = bytes;
    b[5] = 2; // invalid section name length tag
    assert!(binary::decode(&b).is_err());
}

/// Replaces compiled code with invalid jumps, local access, return types and incomplete or
/// unreachable instructions; requires verifier rejection.
#[test]
fn independent_verifier() {
    let base = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 1;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    for code in [
        vec![Op::Jump(0)],
        vec![Op::LoadLocal(0), Op::Return],
        vec![Op::Const(Value::Bool(true)), Op::Return],
        vec![Op::Const(Value::Int(1))],
        vec![Op::Const(Value::Int(1)), Op::Return, Op::Return],
    ] {
        let mut m = base.clone();
        m.functions[0].code = code;
        assert!(verifier::verify(&m).is_err());
    }
}

/// Checks that linking fails if the required library is absent or exposes an incompatible function
/// signature.
#[test]
fn reject_wrong_library() {
    let libs = vec![(
        "math".into(),
        build(
            &["export fn Double(int x) int {\n\treturn x * 2;\n}\n"],
            true,
            &[],
        ),
    )];
    let app = build(
        &["@use math \"math\"\nexport fn Evaluate() int {\n\treturn math::Double(21);\n}\n"],
        false,
        &libs,
    );
    assert!(Program::link(&app, &[]).is_err());
    let wrong = vec![(
        "math".into(),
        build(
            &["export fn Double(bool x) bool {\n\treturn x;\n}\n"],
            true,
            &[],
        ),
    )];
    assert!(Program::link(&app, &wrong).is_err());
}

/// Rejects unsupported syntax, wrong result types, unresolved calls, invalid variable scope and
/// duplicate exports.
#[test]
fn reject_unsupported_language_and_type_errors() {
    for src in [
        "package test\nexport fn Evaluate() {}\n",
        "export fn Evaluate() {\n\tfor 42 {\n\t}\n}\n",
        "export fn Evaluate() int {\n\treturn true;\n}\n",
        "export fn Evaluate() int {\n\treturn fetch();\n}\n",
        "export fn Evaluate() int {\n\tif true {\n\t\tint x = 1;\n\t}\n\treturn x;\n}\n",
        "export fn Evaluate() int {\n\treturn 1 + false;\n}\n",
        "export fn Evaluate() int {\n\treturn 1;\n}\nexport fn Evaluate() int {\n\treturn 2;\n}\n",
    ] {
        assert!(
            compiler::compile(&[src], false, &[]).is_err(),
            "accepted {src}"
        );
    }
}

/// Checks identical compilation output, canonical re-encoding and the expected execution result.
#[test]
fn deterministic_roundtrip() {
    let src =
        "export fn Evaluate() int {\n\tint a = 5;\n\tif a >= 5 {\n\t\ta++;\n\t}\n\treturn a;\n}\n";
    let a = build(&[src], false, &[]);
    let b = build(&[src], false, &[]);
    assert_eq!(a, b);
    assert_eq!(binary::encode(&binary::decode(&a).unwrap()).unwrap(), a);
    let mut v = Vm::new(Program::link(&a, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(6)));
}

/// Checks generated integer arithmetic and comparisons, including equality boundaries for ordered
/// operators.
#[test]
fn arithmetic_and_comparison_codegen_regression() {
    for (expression, expected) in [
        ("7 + 3", 10),
        ("7 - 3", 4),
        ("7 * 3", 21),
        ("7 / 3", 2),
        ("7 % 3", 1),
    ] {
        let source = format!("export fn Evaluate() int {{\n\treturn {expression};\n}}\n");
        let mut machine = vm(&source, Limits::default());
        assert_eq!(
            machine.invoke("Evaluate", &[]).unwrap(),
            Some(Value::Int(expected)),
            "{expression}"
        );
    }
    for (expression, expected) in [
        ("2 < 3", true),
        ("3 < 3", false),
        ("2 <= 3", true),
        ("3 <= 3", true),
        ("4 <= 3", false),
        ("4 > 3", true),
        ("3 > 3", false),
        ("2 > 3", false),
        ("4 >= 3", true),
        ("3 >= 3", true),
        ("2 >= 3", false),
    ] {
        let source = format!("export fn Evaluate() bool {{\n\treturn {expression};\n}}\n");
        let mut machine = vm(&source, Limits::default());
        assert_eq!(
            machine.invoke("Evaluate", &[]).unwrap(),
            Some(Value::Bool(expected)),
            "{expression}"
        );
    }
}

/// Checks NXBF magic and rejects the removed NXBC container.
#[test]
fn unversioned_binary_header() {
    let bytes = build(
        &["export fn Evaluate() int {\n\treturn 1;\n}\n"],
        false,
        &[],
    );
    assert_eq!(&bytes[..5], b"NXBF\x02");
    let mut incompatible = bytes.clone();
    incompatible[0] = 0;
    assert!(binary::decode(&incompatible).is_err());
    let mut legacy = bytes;
    legacy[..4].copy_from_slice(b"NXBC");
    assert!(binary::decode(&legacy).is_err());
    assert!(binary::read_linking_metadata(&legacy).is_err());
    let legacy_header = b"NXBCS\0\0\0\0\0\0\0\0\0";
    assert!(binary::decode(legacy_header).is_err());
    assert!(binary::read_linking_metadata(legacy_header).is_err());
}

/// Deep expression emission uses a worklist rather than the native call stack.
#[test]
fn deep_unary_expression_codegen() {
    let source = format!(
        "export fn Evaluate() bool {{\n\treturn {}true;\n}}\n",
        "!".repeat(180)
    );
    let mut machine = vm(&source, Limits::default());
    assert_eq!(
        machine.invoke("Evaluate", &[]).unwrap(),
        Some(Value::Bool(true))
    );
}

/// The linking section can be read independently of executable bodies and
/// preserves the actual version of each supplied dependency.
#[test]
fn linking_section_roundtrip_and_bounds() {
    let mut lib = compiler::compile_named(
        &["export fn Answer() int {\n\treturn 42;\n}\n"],
        true,
        Some("demo/math"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    let version = LibraryVersion {
        major: 2,
        minor: 7,
        patch: 3,
    };
    assert_eq!(lib.library_version, Some(LibraryVersion::INITIAL));
    lib.library_version = Some(version);
    let lib_bytes = binary::encode(&lib).unwrap();
    let mut expected = lib.clone();
    expected.language = Language::PlusPlus; // viewless library has no source-language marker
    assert_eq!(binary::decode(&lib_bytes).unwrap(), expected);
    let (_, is_library, info) = binary::read_linking_metadata(&lib_bytes).unwrap();
    assert!(is_library);
    assert_eq!(info.identity.as_deref(), Some("demo/math"));
    assert_eq!(info.library_version, Some(version));

    let libs = vec![("demo/math".into(), lib_bytes)];
    let mut app = compiler::compile(
        &["@use demo::math\nexport fn Evaluate() int {\n\treturn math::Answer();\n}\n"],
        false,
        &libs,
    )
    .unwrap();
    let bytes = binary::encode(&app).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), app);
    let container = binary::nxbf::decode(&bytes).unwrap();
    let link = container.sections[binary::nxbf::LINK];
    // The metadata reader needs valid framing, not executable payloads.
    let metadata_only = binary::nxbf::encode(
        container.header,
        &[
            link,
            binary::nxbf::Section {
                name: binary::nxbf::UI,
                required: true,
                payload: &[],
            },
        ],
    )
    .unwrap();
    let (language, is_library, info) = binary::read_linking_metadata(&metadata_only).unwrap();
    assert_eq!(language, app.language);
    assert!(!is_library);
    assert_eq!(info.library_version, None);
    assert_eq!(info.dependencies, vec![String::from("demo/math")]);
    assert_eq!(info.dependency_versions["demo/math"], version);
    assert_eq!(info.imports, app.imports);
    assert!(binary::decode(&metadata_only).is_err());
    for len in 0..metadata_only.len() {
        assert!(binary::read_linking_metadata(&metadata_only[..len]).is_err());
    }
    let mut extra = link.payload.to_vec();
    extra.push(0);
    for payload in [
        &[][..],
        &link.payload[..link.payload.len() - 1],
        extra.as_slice(),
    ] {
        let malformed = common::replace_section(&bytes, binary::nxbf::LINK, payload);
        assert!(binary::read_linking_metadata(&malformed).is_err());
        assert!(binary::decode(&malformed).is_err());
    }
    app.dependency_versions.clear();
    assert!(binary::encode(&app)
        .unwrap_err()
        .contains("dependency versions"));
    app.dependency_versions.insert("demo/math".into(), version);
    app.library_version = Some(version);
    assert!(binary::encode(&app).unwrap_err().contains("module kind"));
    lib.library_version = None;
    assert!(binary::encode(&lib).unwrap_err().contains("module kind"));
}

#[test]
fn typed_opcodes_compiler_roundtrip_and_verifier() {
    let source = r#"struct Pair {
	int value;
}
export fn Equal() bool {
	Pair a = Pair(42);
	Pair b = Pair(42);
	return a == b;
}
export fn Calculate(int a, int b) int {
	return -((a + b) * (a - b) / b % a);
}
export fn Compare(int a, int b) bool {
	return a < b && a <= b;
}
"#;
    let m = compiler::compile(&[source], false, &[]).unwrap();
    let function = |name| m.functions.iter().find(|f| f.name == name).unwrap();
    let calc = &function("Calculate").code;
    for op in [
        Op::Add(Type::Int),
        Op::Sub(Type::Int),
        Op::Mul(Type::Int),
        Op::Div(Type::Int),
        Op::Rem(Type::Int),
        Op::Neg(Type::Int),
    ] {
        assert!(calc.contains(&op));
    }
    let compare = &function("Compare").code;
    assert!(compare.contains(&Op::Lt(Type::Int)));
    assert!(compare.contains(&Op::Le(Type::Int)));
    assert!(function("Equal")
        .code
        .iter()
        .any(|op| matches!(op, Op::Eq(Type::Struct(name, _)) if name == "Pair")));
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    let mut machine = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(
        machine.invoke("Equal", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        machine
            .invoke("Calculate", &[Value::Int(7), Value::Int(3)])
            .unwrap(),
        Some(Value::Int(-6))
    );
    assert_eq!(
        machine
            .invoke("Compare", &[Value::Int(2), Value::Int(3)])
            .unwrap(),
        Some(Value::Bool(true))
    );

    for (name, replacement) in [
        ("Calculate", Op::Add(Type::Float64)),
        ("Equal", Op::Eq(Type::Int)),
        ("Compare", Op::Lt(Type::Bool)),
    ] {
        let mut bad = m.clone();
        let f = bad.functions.iter_mut().find(|f| f.name == name).unwrap();
        let op = f
            .code
            .iter_mut()
            .find(|op| binary::opcode_tag(op) == binary::opcode_tag(&replacement))
            .unwrap();
        *op = replacement;
        assert!(verifier::verify(&bad).is_err());
        assert!(binary::encode(&bad).is_err());
    }
    assert!(data_ops::numeric_binary(&Op::Add(Type::Byte), Value::Int(1), Value::Int(2)).is_err());
}
