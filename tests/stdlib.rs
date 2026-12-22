//! Standard-library catalog, deterministic operations and VM integration.

use nexa::{
    vm::{Execution, Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};
use std::{collections::BTreeSet, sync::Arc};

/// Compiles `src` (`&str`) with `library` (`bool`), dependencies `libs` (`&[(String, Vec<u8>)
/// ]`) and `reg` (`&contracts::Registry`), returning encoded `Vec<u8>`.
fn build(
    src: &str,
    library: bool,
    libs: &[(String, Vec<u8>)],
    reg: &contracts::Registry,
) -> Vec<u8> {
    binary::encode(
        &compiler::compile_named(&[src], library, library.then_some("numbers"), libs, reg).unwrap(),
    )
    .unwrap()
}

/// Resolves library `path` (`&str`) and operation `name` (`&str`), executes with owned `args`
/// (`Vec<Value>`) without native fuel charges, and returns the sole resulting `Value`.
fn eval(path: &str, name: &str, args: Vec<Value>) -> Value {
    let (id, _) = stdlib::named(path, name).unwrap();
    let mut stack = args;
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(stack.len(), 1);
    stack.pop().unwrap()
}

/// Constructs a validated string `Value` from `s` (`&str`).
fn txt(s: &str) -> Value {
    Value::text(s).unwrap()
}

/// Converts integer slice `a` (`&[i64]`) into a Nexa integer-slice `Value`.
fn ints(a: &[i64]) -> Value {
    Value::make(
        Type::Slice(Arc::new(Type::Int)),
        a.iter().copied().map(Value::Int).collect(),
    )
    .unwrap()
}

/// Converts byte slice `a` (`&[u8]`) into a Nexa byte-slice `Value`.
fn bytes(a: &[u8]) -> Value {
    Value::make(
        Type::Slice(Arc::new(Type::Byte)),
        a.iter().copied().map(Value::Byte).collect(),
    )
    .unwrap()
}

/// Converts string slice `a` (`&[&str]`) into a Nexa string-slice `Value`.
fn strings(a: &[&str]) -> Value {
    Value::make(
        Type::Slice(Arc::new(Type::String)),
        a.iter().map(|s| txt(s)).collect(),
    )
    .unwrap()
}

/// Constructs a typed result tuple `Value` from `v` (`Value`) and optional error text `e`
/// (`Option<&str>`).
fn pair(v: Value, e: Option<&str>) -> Value {
    Value::make(
        Type::Tuple(vec![v.ty(), Type::Error].into()),
        vec![v, Value::Error(e.map(Arc::from))],
    )
    .unwrap()
}

/// Checks that built-in operations have unique IDs and names and valid catalog signatures.
#[test]
fn builtin_catalog_has_unique_ids_and_valid_signatures() {
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for (path, name, id, sig) in stdlib::catalog() {
        assert!(ids.insert(id));
        assert!(names.insert((path, name)));
        assert!(stdlib::reserved_id(id));
        assert_eq!(stdlib::lookup(id).unwrap().signature(), sig);
        assert_eq!(stdlib::named(path, name), Some((id, sig.clone())));
        for t in sig.args.iter().chain(sig.result.iter()) {
            t.validate().unwrap();
        }
    }
    assert_eq!(ids.len(), 571);
    for (path, name, id, _) in stdlib::typed_catalog() {
        assert!(ids.insert(id));
        assert!(names.insert((path, name)));
    }
    assert_eq!(ids.len(), 573);
    for name in ["Parse", "Sanitize", "Text", "Select", "Unescape"] {
        assert!(stdlib::named("std/html", name).is_none());
    }
}

/// Checks deterministic string, integer math and collection operations, including sorting and
/// membership.
#[test]
fn strings_math_and_collections() {
    let s = "std/strings";
    let m = "std/math";
    let c = "std/collections";
    for (name, input, expected) in [
        ("ToUpper", "Straße", "STRASSE"),
        ("ToLower", "NEXA", "nexa"),
        ("Trim", " x ", "x"),
    ] {
        assert_eq!(eval(s, name, vec![txt(input)]), txt(expected));
    }
    for name in ["Contains", "StartsWith", "EndsWith"] {
        assert_eq!(eval(s, name, vec![txt("aba"), txt("a")]), Value::Bool(true));
    }
    assert_eq!(eval(s, "Len", vec![txt("aö🦀")]), Value::Int(3));
    assert_eq!(
        eval(s, "ReplaceAll", vec![txt("aba"), txt("a"), txt("x")]),
        txt("xbx")
    );
    assert_eq!(
        eval(s, "Split", vec![txt("a,b"), txt(",")]),
        strings(&["a", "b"])
    );
    assert_eq!(
        eval(s, "Join", vec![strings(&["a", "b"]), txt("|")]),
        txt("a|b")
    );
    assert_eq!(
        eval(s, "Slice", vec![txt("aö🦀"), Value::Int(1), Value::Int(3)]),
        pair(txt("ö🦀"), None)
    );
    assert_eq!(
        eval(s, "Slice", vec![txt("a"), Value::Int(-1), Value::Int(0)]),
        pair(txt(""), Some("slice bounds"))
    );
    assert_eq!(eval(m, "Abs", vec![Value::Int(-42)]), Value::Int(42));
    for (name, v) in [("Min", 2), ("Max", 6), ("Gcd", 2)] {
        assert_eq!(
            eval(m, name, vec![Value::Int(2), Value::Int(6)]),
            Value::Int(v)
        );
    }
    assert_eq!(
        eval(
            m,
            "Clamp",
            vec![Value::Int(9), Value::Int(0), Value::Int(5)]
        ),
        pair(Value::Int(5), None)
    );
    assert_eq!(
        eval(m, "Pow", vec![Value::Int(2), Value::Int(10)]),
        pair(Value::Int(1024), None)
    );
    assert_eq!(
        eval(m, "Pow", vec![Value::Int(2), Value::Int(63)]),
        pair(Value::Int(0), Some("arithmetic overflow"))
    );
    assert_eq!(eval(c, "Sum", vec![ints(&[20, 22])]), Value::Int(42));
    assert_eq!(
        eval(c, "SortInts", vec![ints(&[3, 1, 2])]),
        ints(&[1, 2, 3])
    );
    assert_eq!(
        eval(c, "ReverseInts", vec![ints(&[3, 1, 2])]),
        ints(&[2, 1, 3])
    );
    assert_eq!(
        eval(c, "SortStrings", vec![strings(&["z", "a"])]),
        strings(&["a", "z"])
    );
    assert_eq!(
        eval(c, "ContainsInt", vec![ints(&[3, 1, 2]), Value::Int(2)]),
        Value::Bool(true)
    );
}

/// Checks scalar conversion, UTF-8 and hexadecimal encoding, invalid inputs and Gregorian
/// leap-year calculations.
#[test]
fn conversion_encoding_and_calendar() {
    let c = "std/convert";
    let e = "std/encoding";
    let t = "std/time";
    assert_eq!(eval(c, "IntToString", vec![Value::Int(-42)]), txt("-42"));
    assert_eq!(
        eval(c, "ParseInt", vec![txt("oops")]),
        pair(Value::Int(0), Some("invalid integer"))
    );
    assert_eq!(
        eval(c, "ParseInt", vec![txt("42")]),
        pair(Value::Int(42), None)
    );
    assert_eq!(
        eval(c, "BoolToString", vec![Value::Bool(true)]),
        txt("true")
    );
    assert_eq!(
        eval(c, "ParseBool", vec![txt("false")]),
        pair(Value::Bool(false), None)
    );
    assert_eq!(
        eval(e, "Utf8Encode", vec![txt("ö")]),
        pair(bytes(&[195, 182]), None)
    );
    assert_eq!(
        eval(e, "Utf8Decode", vec![bytes(&[195, 182])]),
        pair(txt("ö"), None)
    );
    assert_eq!(
        eval(e, "HexEncode", vec![bytes(&[195, 182])]),
        pair(txt("c3b6"), None)
    );
    assert_eq!(
        eval(e, "HexDecode", vec![txt("C3B6")]),
        pair(bytes(&[195, 182]), None)
    );
    assert_eq!(
        eval(e, "HexDecode", vec![txt("xx")]),
        pair(bytes(&[]), Some("invalid hex digit"))
    );
    assert_eq!(
        eval(e, "Utf8Decode", vec![bytes(&[255])]),
        pair(txt(""), Some("invalid UTF-8"))
    );
    let (id, _) = stdlib::named(e, "HexEncode").unwrap();
    assert!(stdlib::execute(id, &mut vec![ints(&[-1])]).is_err());
    assert_eq!(
        eval("std/bytes", "Len", vec![bytes(&[1, 2])]),
        Value::Int(2)
    );
    assert_eq!(
        eval(t, "IsLeapYear", vec![Value::Int(1900)]),
        Value::Bool(false)
    );
    assert_eq!(
        eval(t, "DaysInMonth", vec![Value::Int(2000), Value::Int(2)]),
        pair(Value::Int(29), None)
    );
}

/// Checks that built-in calls compile to ordinary imports and execute locally in
/// applications and linked libraries without host functions.
#[test]
fn compile_link_execute_without_host_functions() {
    let reg = contracts::Registry::default();
    let b = build(include_str!("fixtures/stdlib.nxsh"), false, &[], &reg);
    let m = binary::decode(&b).unwrap();
    assert!(m.hosts.is_empty());
    assert!(!m.imports.is_empty());
    assert!(m.dependencies.is_empty());
    for i in &m.imports {
        assert_eq!(
            stdlib::named(&i.alias, &i.symbol),
            Some((i.target, i.signature.clone()))
        );
        assert!(!i.asynchronous);
    }
    assert!(m
        .functions
        .iter()
        .flat_map(|f| &f.code)
        .any(|o| matches!(o, Op::CallImport(i) if m.imports.iter().any(|entry| entry.id == *i))));
    assert_eq!(binary::encode(&m).unwrap(), b);
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(txt("NEXA | 42")));
    let libs = vec![(
        "numbers".into(),
        build(include_str!("fixtures/stdlib-lib.nxsh"), true, &[], &reg),
    )];
    let b = build(
        include_str!("fixtures/stdlib-linked.nxsh"),
        false,
        &libs,
        &reg,
    );
    let mut vm = Vm::new(Program::link(&b, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(txt("42")));
}

/// Checks that an external host namespace requires its registry and produces a host request
/// before a built-in string operation resumes.
#[test]
fn host_namespace_remains_external_and_not_a_standard_function() {
    let r = contracts::parse("function - demo/files Read string string").unwrap();
    let b = build("@use files \"demo/files\"\n@use strings \"std/strings\"\nexport fn Evaluate() string {\n\treturn strings::ToUpper(files::Read(\"a\"));\n}\n", false, &[], &r);
    let m = binary::decode(&b).unwrap();
    assert_eq!(m.hosts[0].alias, "demo/files");
    assert!(Program::link(&b, &[]).is_err());
    let mut vm = Vm::new(
        Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let Execution::AwaitingHost(req) = vm.start(Id::symbol("function", "Evaluate"), &[]).unwrap()
    else {
        panic!("expected host request")
    };
    assert_eq!(
        req.function,
        nexa::contracts::function_id("demo/files", "Read")
    );
    assert_eq!(
        vm.resume(req.sequence, Some(txt("nexa"))).unwrap(),
        Execution::Completed(Some(txt("NEXA")))
    );
}

/// Checks that pure built-in string operations are usable in reactive bindings and update after
/// an input event.
#[test]
fn standard_calls_allowed_in_reactive_expressions() {
    let r = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let b = build(include_str!("fixtures/stdlib-ui.nxsh"), false, &[], &r);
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
    let batch = vm.take_patches();
    assert!(batch.patches.iter().any(|p| matches!(p, ui::Patch::Set {
        value,
        ..
    }
    if value == &txt("NEXA"))));
    vm.dispatch(
        batch.generation,
        1,
        nexa::contracts::component_event_id("input", "change"),
        &[txt("Ada")],
    )
    .unwrap();
    let b = vm.take_patches();
    assert!(b.patches.iter().any(|p| matches!(p, ui::Patch::Set {
        value,
        ..
    }
    if value == &txt("ADA"))));
}

/// Native imports remain available in synchronous lifecycle hooks, while guest
/// library imports remain forbidden there.
#[test]
fn standard_import_allowed_in_lifecycle_hook() {
    let r = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let source = r#"@use strings "std/strings"
component Main() {
	state string name = "initial";
	on mount {
		name = strings::ToUpper("Nexa");
	}
	viewnml {
		<text>{name}</text>
	}
}
"#;
    let b = build(source, false, &[], &r);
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
    assert!(vm
        .take_patches()
        .patches
        .iter()
        .any(|p| matches!(p, ui::Patch::Set { value, .. } if value == &txt("NEXA"))));
    let lib = binary::encode(
        &compiler::compile_named(
            &["export fn Upper() string {\n\treturn \"NEXA\";\n}\n"],
            true,
            Some("demo/names"),
            &[],
            &r,
        )
        .unwrap(),
    )
    .unwrap();
    let libs = vec![("demo/names".into(), lib)];
    let guest = source
        .replace("std/strings", "demo/names")
        .replace("strings.ToUpper(\"Nexa\")", "names.Upper()");
    assert!(compiler::compile_with_registry(&[&guest], false, &libs, &r).is_err());
}

/// Rejects reserved ID shadowing, invalid source imports, forged built-in calls and excessive
/// output requirements; native calls do not charge fuel.
#[test]
fn reject_forged_ids_shadowing_and_oversized_output() {
    let (id, _) = stdlib::named("std/math", "Abs").unwrap();
    assert!(contracts::parse(&format!("function {id} demo Fake int int")).is_err());
    assert!(contracts::parse("function - std/math Fake int int").is_err());
    assert!(contracts::parse(&format!("component {id} fake")).is_err());
    for source in ["@use missing \"std/missing\"\nexport fn Evaluate() {}\n", "@use math \"std/math\"\nexport fn Evaluate() int {\n\treturn math::Abs(true);\n}\n", "export fn Evaluate() int {\n\treturn math.Abs(1);\n}\n", "@use math \"std/math\"\n@use math \"math\"\nexport fn Evaluate() {}\n", "@use math \"std/math\"\nexport async fn Evaluate() int {\n\treturn await math::Abs(1);\n}\n"] {
        assert!(compiler::compile(&[source], false, &[]).is_err(), "accepted {source}");
    }
    let mut m = compiler::compile(
        &["@use math \"std/math\"\nexport fn Evaluate() int {\n\treturn math::Abs(-1);\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    let op = f
        .code
        .iter_mut()
        .find(|o| matches!(o, Op::CallImport(_)))
        .unwrap();
    *op = Op::CallImport(Id::new(1).unwrap());
    assert!(verifier::verify(&m).is_err());
    let (id, _) = stdlib::named("std/strings", "ToUpper").unwrap();
    let mut stack = vec![txt("Nexa")];
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(stack, vec![txt("NEXA")]);

    assert!(stdlib::execute(id, &mut vec![Value::Int(1)]).is_err());
    let (id, _) = stdlib::named("std/strings", "ReplaceAll").unwrap();
    let mut stack = vec![txt("aa"), txt("a"), txt(&"x".repeat(65_536))];
    let budget = limits::Allowance::new(100_000);
    assert!(stdlib::execute(id, &mut stack.clone()).is_err());
    drop(budget);
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(stack, vec![txt(&"x".repeat(131_072))]);
}

/// Rejects forged native import metadata, direct builtin IDs, async/deferred calls,
/// and the two removed wire opcodes. Standard functions cannot be shadowed by a library.
#[test]
fn native_import_validation_and_removed_opcodes() {
    let m = compiler::compile(
        &["@use math \"std/math\"\nexport fn Evaluate() int {\n\treturn math::Abs(-1);\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let (id, _) = stdlib::named("std/math", "Abs").unwrap();
    assert_eq!(m.imports.len(), 1);
    let i = &m.imports[0];
    assert_eq!(i.target, id);
    assert_ne!(i.id, id);
    for forged in [
        Import {
            target: Id::new(1).unwrap(),
            ..i.clone()
        },
        Import {
            alias: "std/strings".into(),
            ..i.clone()
        },
        Import {
            symbol: "Max".into(),
            ..i.clone()
        },
        Import {
            asynchronous: true,
            ..i.clone()
        },
        Import {
            signature: Signature {
                args: vec![Type::Bool],
                result: Some(Type::Int),
            },
            ..i.clone()
        },
        Import { id, ..i.clone() },
    ] {
        let mut bad = m.clone();
        bad.imports[0] = forged;
        assert!(verifier::verify(&bad).is_err());
    }
    for forged in [
        Op::CallImport(id),
        Op::AwaitImport(i.id),
        Op::DeferImport(i.id),
    ] {
        let mut bad = m.clone();
        let op = bad
            .functions
            .iter_mut()
            .flat_map(|f| &mut f.code)
            .find(|o| matches!(o, Op::CallImport(_)))
            .unwrap();
        *op = forged;
        assert!(verifier::verify(&bad).is_err());
    }
    let mut bad = m.clone();
    let mut duplicate = i.clone();
    duplicate.id = Id::symbol("test", "duplicate");
    bad.imports.push(duplicate);
    assert!(verifier::verify(&bad).is_err());
    let bytes = binary::encode(&m).unwrap();
    let (link, _) = common::section_offset(&bytes, binary::nxbf::LINK);
    let (_, prefix) = common::small_uint(&bytes[link..]);
    let table_start = link + prefix;
    assert_eq!(bytes[table_start], 0x0b); // small fixture: UINT8 table count
    let n = usize::from(bytes[table_start + 1]);
    let symbols = &bytes[table_start + 2..table_start + 2 + 16 * n];
    let id_bytes = i.id.bytes();
    let index = symbols
        .chunks_exact(16)
        .position(|raw| raw == id_bytes.as_slice())
        .unwrap();
    let instruction = [18u8, 0x0b, index as u8];
    let (start, len) = common::section_offset(&bytes, binary::nxbf::CODE);
    let positions: Vec<_> = bytes[start..start + len]
        .windows(instruction.len())
        .enumerate()
        .filter_map(|(pos, window)| (window == instruction.as_slice()).then_some(start + pos))
        .collect();
    assert_eq!(positions.len(), 1);
    for opcode in [45u8, 52] {
        let mut bad = bytes.clone();
        bad[positions[0]] = opcode;
        assert!(binary::decode(&bad).is_err());
    }
    assert!(Program::link(&bytes, &[("std/math".into(), bytes.clone())]).is_err());
}

/// Checks canonical Base64 encoding and decoding, rejects malformed padding and oversized
/// output, and checks byte concatenation and equality.
#[test]
fn extended_encoding_and_bytes() {
    let e = "std/encoding";
    let b = "std/bytes";
    for (raw, encoded) in [
        (vec![], ""),
        (vec![102], "Zg=="),
        (vec![102, 111], "Zm8="),
        (vec![102, 111, 111], "Zm9v"),
        (vec![0, 42, 255], "ACr/"),
    ] {
        assert_eq!(
            eval(e, "Base64Encode", vec![bytes(&raw)]),
            pair(txt(encoded), None)
        );
        assert_eq!(
            eval(e, "Base64Decode", vec![txt(encoded)]),
            pair(bytes(&raw), None)
        );
    }
    for invalid in ["Zg=", "Zh==", "Zm9=", "Zg==AAAA", "====", "Zm8\n", "_AAA"] {
        let v = eval(e, "Base64Decode", vec![txt(invalid)]);
        assert!(matches!(v, Value::Tuple(_, a) if matches!(&a[1], Value::Error(Some(_)))));
    }
    assert_eq!(
        eval(b, "Concat", vec![bytes(&[0]), bytes(&[42, 255])]),
        pair(bytes(&[0, 42, 255]), None)
    );
    assert_eq!(
        eval(b, "Equal", vec![bytes(&[1, 2]), bytes(&[1, 3])]),
        Value::Bool(false)
    );
    let large = eval(e, "Base64Decode", vec![txt(&"AAAA".repeat(86))]);
    assert_eq!(large, pair(bytes(&vec![0; 258]), None));
}

/// Checks finite float operations, formatting precision, Unicode indexing and bounded string
/// repetition.
#[test]
fn extended_floats_strings_and_format() {
    let m = "std/math";
    let f = "std/format";
    let s = "std/strings";
    let c = "std/convert";
    let float = |n: f64| Value::float(n).unwrap();
    assert_eq!(
        eval(m, "Sqrt", vec![float(1764.0)]),
        pair(float(42.0), None)
    );
    assert_eq!(
        eval(m, "Sqrt", vec![float(-1.0)]),
        pair(float(0.0), Some("negative square root"))
    );
    for (name, input, want) in [
        ("FloatAbs", -42.0, 42.0),
        ("Floor", -1.1, -2.0),
        ("Ceil", -1.1, -1.0),
        ("Round", -1.5, -2.0),
        ("Trunc", -1.9, -1.0),
    ] {
        assert_eq!(eval(m, name, vec![float(input)]), float(want));
    }
    assert_eq!(
        eval(m, "FloatMin", vec![float(5.5), float(4.5)]),
        float(4.5)
    );
    assert_eq!(
        eval(m, "FloatMax", vec![float(5.5), float(4.5)]),
        float(5.5)
    );
    assert_eq!(
        eval(c, "ParseFloat", vec![txt("42.5")]),
        pair(float(42.5), None)
    );
    assert_eq!(
        eval(c, "ParseFloat", vec![txt("NaN")]),
        pair(float(0.0), Some("non-finite float"))
    );
    assert_eq!(eval(c, "FloatToString", vec![float(42.5)]), txt("42.5"));
    assert_eq!(
        eval(f, "Int", vec![Value::Int(i64::MIN), Value::Int(16)]),
        pair(txt("-8000000000000000"), None)
    );
    assert_eq!(
        eval(f, "Float", vec![float(42.5), Value::Int(2)]),
        pair(txt("42.50"), None)
    );
    assert_eq!(
        eval(f, "Float", vec![float(1.0), Value::Int(19)]),
        pair(txt(""), Some("invalid float precision"))
    );
    assert_eq!(
        eval(s, "Repeat", vec![txt("ö"), Value::Int(2)]),
        pair(txt("öö"), None)
    );
    assert_eq!(
        eval(s, "Index", vec![txt("aö🦀"), txt("🦀")]),
        Value::Int(2)
    );
    assert_eq!(
        eval(s, "Repeat", vec![txt("x"), Value::Int(65_536)]),
        pair(txt(&"x".repeat(65_536)), None)
    );
}

/// Checks strict JSON syntax, Unicode quoting, canonical string maps
/// and scalar encoding.
#[test]
fn extended_json_strict_and_typed() {
    let j = "std/json";
    for valid in [
        "null",
        " [1, -2.0e+3, true, {\"x\":\"y\"}] ",
        r#""\uD83E\uDD80""#,
    ] {
        assert_eq!(
            eval(j, "Valid", vec![txt(valid)]),
            Value::Bool(true),
            "{valid}"
        );
    }
    for invalid in [
        "01",
        "1.",
        "1e+",
        "[1,]",
        "{\"a\":1,\"a\":2}",
        r#""\uD800""#,
        "true false",
        "\"\n\"",
    ] {
        assert_eq!(
            eval(j, "Valid", vec![txt(invalid)]),
            Value::Bool(false),
            "{invalid}"
        );
    }
    let deep = format!("{}0{}", "[".repeat(10), "]".repeat(10));
    assert_eq!(eval(j, "Valid", vec![txt(&deep)]), Value::Bool(true));
    assert_eq!(
        eval(j, "Quote", vec![txt("a\n\"🦀")]),
        pair(txt("\"a\\n\\\"🦀\""), None)
    );
    assert_eq!(
        eval(j, "Unquote", vec![txt(r#""\uD83E\uDD80""#)]),
        pair(txt("🦀"), None)
    );
    let ty = Type::Map(Arc::new(Type::String), Arc::new(Type::String));
    let m = Value::make(ty, vec![txt("b"), txt("42"), txt("a"), txt("ö")]).unwrap();
    let json = txt(r#"{"a":"ö","b":"42"}"#);
    assert_eq!(
        eval(j, "EncodeStringMap", vec![m.clone()]),
        pair(json.clone(), None)
    );
    assert_eq!(eval(j, "DecodeStringMap", vec![json]), pair(m, None));
    assert_eq!(
        eval(j, "EncodeStrings", vec![strings(&["a", "b"])]),
        pair(txt(r#"["a","b"]"#), None)
    );
    assert_eq!(
        eval(j, "EncodeInt", vec![Value::Int(42)]),
        pair(txt("42"), None)
    );
    assert_eq!(
        eval(j, "EncodeBool", vec![Value::Bool(true)]),
        pair(txt("true"), None)
    );
    assert_eq!(
        eval(j, "EncodeFloat", vec![Value::float(42.5).unwrap()]),
        pair(txt("42.5"), None)
    );
    let (id, _) = stdlib::named(j, "Valid").unwrap();
    let mut stack = vec![txt("[]")];
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(stack, vec![Value::Bool(true)]);
}

/// Checks extended formatting, Base64 and JSON operations through compiled guest bytecode.
#[test]
fn extended_std_compiles_and_executes_through_vm() {
    let b = build(
        include_str!("fixtures/stdlib-extended.nxsh"),
        false,
        &[],
        &contracts::Registry::default(),
    );
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(
        vm.invoke("Evaluate", &[]).unwrap(),
        Some(txt("42.00 | ACr/"))
    );
    assert_eq!(vm.invoke("Base64", &[]).unwrap(), Some(txt("ACr/")));
    assert_eq!(
        vm.invoke("Decode64", &[]).unwrap(),
        Some(bytes(&[0, 42, 255]))
    );
    assert_eq!(
        vm.invoke("Json", &[]).unwrap(),
        Some(txt(r#"{"nexa":"sharp","value":"42"}"#))
    );
    assert_eq!(
        vm.invoke("JsonRoundtrip", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("StdExpansion", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("BinaryChecksum", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("StdHelpers", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("StdMathExtras", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("StdRegexExtras", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(vm.invoke("StdHash", &[]).unwrap(), Some(Value::Bool(true)));
    assert_eq!(
        vm.invoke("StdCompression", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("StdFormats", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("StdTextFormats", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("StdBitcoin", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("StdBitcoinWalletEncoding", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("StdArchiveZip", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("StdArchiveTar", &[]).unwrap(),
        Some(Value::Bool(true))
    );
}

fn assert_std_error(value: Value) {
    assert!(matches!(value, Value::Tuple(_, items) if matches!(&items[1], Value::Error(Some(_)))));
}

#[test]
fn new_encodings_are_canonical_and_bounded() {
    let e = "std/encoding";
    for (raw, encoded) in [
        (vec![], ""),
        (vec![255], "_w"),
        (vec![255, 255], "__8"),
        (vec![251, 255, 255], "-___"),
    ] {
        assert_eq!(
            eval(e, "Base64UrlEncode", vec![bytes(&raw)]),
            pair(txt(encoded), None)
        );
        assert_eq!(
            eval(e, "Base64UrlDecode", vec![txt(encoded)]),
            pair(bytes(&raw), None)
        );
    }
    for bad in ["_", "_x", "__9", "_w==", "/w", "_w\n"] {
        assert_std_error(eval(e, "Base64UrlDecode", vec![txt(bad)]));
    }
    for (raw, encoded) in [
        (vec![], ""),
        (vec![0, 0, 1], "112"),
        (b"Hello World".to_vec(), "JxF12TrwUP45BMd"),
    ] {
        assert_eq!(
            eval(e, "Base58Encode", vec![bytes(&raw)]),
            pair(txt(encoded), None)
        );
        assert_eq!(
            eval(e, "Base58Decode", vec![txt(encoded)]),
            pair(bytes(&raw), None)
        );
    }
    for bad in ["0", "O", "I", "l", "abc ", "ä"] {
        assert_std_error(eval(e, "Base58Decode", vec![txt(bad)]));
    }
    let (id, _) = stdlib::named(e, "Base58Encode").unwrap();
    let raw = bytes(&vec![1; 257]);
    let mut args = vec![raw.clone()];
    stdlib::execute(id, &mut args).unwrap();
    let encoded = unpair(args.pop().unwrap());
    assert_eq!(unpair(crypto_eval(e, "Base58Decode", vec![encoded])), raw);
    let mut args = vec![bytes(&[1, 2, 3])];
    stdlib::execute(id, &mut args).unwrap();
    assert_eq!(unpair(args.pop().unwrap()), txt("Ldp"));
    for (enc, dec, vector) in [
        ("Bech32Encode", "Bech32Decode", "a12uel5l"),
        ("Bech32mEncode", "Bech32mDecode", "a1lqfn3a"),
    ] {
        assert_eq!(
            eval(e, enc, vec![txt("a"), bytes(&[])]),
            pair(txt(vector), None)
        );
        assert_eq!(
            eval(e, dec, vec![txt(vector), txt("a")]),
            pair(bytes(&[]), None)
        );
        assert_eq!(
            eval(e, dec, vec![txt(&vector.to_ascii_uppercase()), txt("a")]),
            pair(bytes(&[]), None)
        );
        assert_std_error(eval(e, dec, vec![txt(vector), txt("b")]));
        assert_std_error(eval(e, dec, vec![txt("A12uel5l"), txt("a")]));
        assert_std_error(eval(e, enc, vec![txt("a"), bytes(&[32])]));
        assert_std_error(eval(e, enc, vec![txt(&"a".repeat(84)), bytes(&[])]));
    }
    assert_std_error(eval(e, "Bech32Decode", vec![txt("a1lqfn3a"), txt("a")]));
    assert_std_error(eval(e, "Bech32mDecode", vec![txt("a12uel5l"), txt("a")]));
}

#[test]
fn validation_and_uuid_have_explicit_syntax_boundaries() {
    let v = "std/validation";
    for (name, good, bad) in [
        ("Email", "a.b+tag@example.org", "a..b@example.org"),
        ("Email", "a@example.org", "a@example.org@other.org"),
        (
            "URL",
            "https://example.org:443/a%20b?q=x#f",
            "https://example.org/%zz",
        ),
        ("URL", "http://[::1]:8080/", "https://user@example.org/"),
        ("URL", "http://127.0.0.1/", "http://127.1/"),
        ("URL", "https://example.org/", "https://example.org\\evil"),
        ("URL", "https://example.org/", "https://example.org:65536/"),
        ("Domain", "example.org.", "example..org"),
        ("Hostname", "localhost", "-localhost"),
        ("IPv4", "192.0.2.1", "192.0.02.1"),
        ("IPv6", "2001:db8::1", "fe80::1%eth0"),
        (
            "UUID",
            "123e4567-e89b-12d3-a456-426614174000",
            "123e4567e89b12d3a456426614174000",
        ),
    ] {
        assert_eq!(
            eval(v, name, vec![txt(good)]),
            Value::Bool(true),
            "{name}: {good}"
        );
        assert_eq!(
            eval(v, name, vec![txt(bad)]),
            Value::Bool(false),
            "{name}: {bad}"
        );
    }
    let raw = [0u8; 16];
    let uuid = "00000000-0000-0000-0000-000000000000";
    assert_eq!(
        eval("std/uuid", "Format", vec![bytes(&raw)]),
        pair(txt(uuid), None)
    );
    assert_eq!(
        eval("std/uuid", "Parse", vec![txt(uuid)]),
        pair(bytes(&raw), None)
    );
    assert_eq!(
        eval("std/uuid", "V4FromRandomBytes", vec![bytes(&raw)]),
        pair(txt("00000000-0000-4000-8000-000000000000"), None)
    );
    assert_std_error(eval("std/uuid", "Format", vec![bytes(&[1])]));
    assert_std_error(eval("std/uuid", "V4FromRandomBytes", vec![bytes(&[1])]));
}

#[test]
fn csv_roundtrip_and_limits() {
    let rows_type = Type::Slice(Arc::new(Type::Slice(Arc::new(Type::String))));
    let rows = Value::make(
        rows_type.clone(),
        vec![strings(&["a,b", "\"", "ö\n🦀"]), strings(&[""])],
    )
    .unwrap();
    let encoded = "\"a,b\",\"\"\"\",\"ö\n🦀\"\r\n\"\"";
    assert_eq!(
        eval("std/csv", "Encode", vec![rows.clone()]),
        pair(txt(encoded), None)
    );
    assert_eq!(
        eval("std/csv", "Decode", vec![txt(encoded)]),
        pair(rows, None)
    );
    for malformed in ["\"a", "a\"b", "\"a\" b", "a\rb"] {
        assert_std_error(eval("std/csv", "Decode", vec![txt(malformed)]));
    }
    let expanded = unpair(eval("std/csv", "Decode", vec![txt(&",".repeat(4096))]));
    let Value::Sequence(_, rows) = expanded else {
        panic!("expected rows")
    };
    let Value::Sequence(_, cells) = &rows[0] else {
        panic!("expected cells")
    };
    assert_eq!(cells.len(), 4097);
    let empty = Value::make(rows_type.clone(), vec![]).unwrap();
    assert_eq!(eval("std/csv", "Decode", vec![txt("")]), pair(empty, None));
    let empty_row = Value::make(rows_type, vec![strings(&[])]).unwrap();
    assert_std_error(eval("std/csv", "Encode", vec![empty_row]));
}

#[test]
fn decimal_is_exact_and_checked() {
    let d = "std/decimal";
    for (op, a, b, expected) in [
        ("Add", "0.1", "0.2", "0.3"),
        ("Sub", "1.1", "2.2", "-1.1"),
        ("Mul", "1.5", "2", "3"),
        ("Div", "1", "8", "0.125"),
    ] {
        assert_eq!(eval(d, op, vec![txt(a), txt(b)]), pair(txt(expected), None));
    }
    assert_eq!(
        eval(d, "Normalize", vec![txt("-0.000")]),
        pair(txt("0"), None)
    );
    assert_eq!(
        eval(d, "Compare", vec![txt("1.00"), txt("1")]),
        pair(Value::Int(0), None)
    );
    for (op, a, b) in [
        ("Div", "1", "0"),
        ("Div", "1", "3"),
        ("Mul", "0.000000001", "0.1"),
        ("Add", "999999999.999999999", "0.000000001"),
    ] {
        assert_std_error(eval(d, op, vec![txt(a), txt(b)]));
    }
    for bad in [
        "1e3",
        "NaN",
        "1.",
        ".5",
        "1.0000000001",
        "1000000000",
        "+1",
        " 1",
    ] {
        assert_std_error(eval(d, "Normalize", vec![txt(bad)]));
    }
}

#[test]
fn byte_and_collection_extensions() {
    assert_eq!(
        eval(
            "std/bytes",
            "Slice",
            vec![bytes(&[1, 2, 3]), Value::Int(1), Value::Int(3)]
        ),
        pair(bytes(&[2, 3]), None)
    );
    assert_std_error(eval(
        "std/bytes",
        "Slice",
        vec![bytes(&[1]), Value::Int(-1), Value::Int(1)],
    ));
    assert_eq!(
        eval("std/bytes", "Reverse", vec![bytes(&[1, 2])]),
        bytes(&[2, 1])
    );
    assert_eq!(
        eval(
            "std/collections",
            "ReverseStrings",
            vec![strings(&["a", "b"])]
        ),
        strings(&["b", "a"])
    );
    assert_eq!(
        eval(
            "std/collections",
            "ContainsString",
            vec![strings(&["a", "b"]), txt("b")]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        eval(
            "std/collections",
            "IndexString",
            vec![strings(&["a", "b"]), txt("b")]
        ),
        Value::Int(1)
    );
    assert_eq!(
        eval(
            "std/collections",
            "IndexInt",
            vec![ints(&[1, 2]), Value::Int(3)]
        ),
        Value::Int(-1)
    );
}

#[test]
fn binary_integer_roundtrips_and_rejects_wrong_width() {
    let p = "std/binary";
    for (kind, value, le) in [
        ("U16", 0x1234, vec![0x34, 0x12]),
        ("U32", 0xFEDC_BA98, vec![0x98, 0xBA, 0xDC, 0xFE]),
        ("I64", i64::MIN, i64::MIN.to_le_bytes().to_vec()),
        ("I64", i64::MAX, i64::MAX.to_le_bytes().to_vec()),
        ("I64", -42, (-42i64).to_le_bytes().to_vec()),
    ] {
        let mut be = le.clone();
        be.reverse();
        for (order, raw) in [("LE", le), ("BE", be)] {
            let read = format!("Read{kind}{order}");
            let write = format!("Write{kind}{order}");
            assert_eq!(
                eval(p, &read, vec![bytes(&raw)]),
                pair(Value::Int(value), None)
            );
            assert_eq!(
                eval(p, &write, vec![Value::Int(value)]),
                pair(bytes(&raw), None)
            );
            assert_std_error(eval(p, &read, vec![bytes(&raw[..raw.len() - 1])]));
            let mut oversized = raw;
            oversized.push(0);
            assert_std_error(eval(p, &read, vec![bytes(&oversized)]));
        }
    }
    for order in ["LE", "BE"] {
        for (kind, overflow) in [("U16", 65_536), ("U32", 4_294_967_296)] {
            let write = format!("Write{kind}{order}");
            for invalid in [-1, overflow] {
                assert_std_error(eval(p, &write, vec![Value::Int(invalid)]));
            }
        }
    }
}

#[test]
fn checksum_reference_values_without_native_fuel() {
    let p = "std/checksum";
    for (name, check, empty) in [
        ("CRC32", 0xCBF4_3926, 0),
        ("CRC32C", 0xE306_9283, 0),
        ("Adler32", 0x091E_01DE, 1),
    ] {
        assert_eq!(eval(p, name, vec![bytes(b"123456789")]), Value::Int(check));
        assert_eq!(eval(p, name, vec![bytes(b"")]), Value::Int(empty));
        let (id, _) = stdlib::named(p, name).unwrap();
        let mut stack = vec![bytes(b"123456789")];
        stdlib::execute(id, &mut stack).unwrap();
        assert_eq!(stack, vec![Value::Int(check)]);

        assert!(stdlib::execute(id, &mut vec![txt("123456789")]).is_err());
    }
}

#[test]
fn semver_precedence_and_validation() {
    let p = "std/semver";
    let ordered = [
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.beta",
        "1.0.0-beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
    ];
    for versions in ordered.windows(2) {
        assert_eq!(
            eval(p, "Compare", vec![txt(versions[0]), txt(versions[1])]),
            pair(Value::Int(-1), None)
        );
        assert_eq!(
            eval(p, "Compare", vec![txt(versions[1]), txt(versions[0])]),
            pair(Value::Int(1), None)
        );
    }
    assert_eq!(
        eval(p, "Parse", vec![txt("1.2.3-rc.1+001")]),
        pair(strings(&["1", "2", "3", "rc.1", "001"]), None)
    );
    assert_eq!(
        eval(p, "Parse", vec![txt("1.2.3")]),
        pair(strings(&["1", "2", "3", "", ""]), None)
    );
    assert_eq!(
        eval(p, "Compare", vec![txt("1.0.0+a"), txt("1.0.0+b")]),
        pair(Value::Int(0), None)
    );
    assert_eq!(
        eval(
            p,
            "Compare",
            vec![
                txt("999999999999999999999999.0.0"),
                txt("1000000000000000000000000.0.0")
            ]
        ),
        pair(Value::Int(-1), None)
    );
    for invalid in [
        "",
        "v1.2.3",
        "1.2",
        "1.2.3.4",
        "01.2.3",
        "1.2.3-01",
        "1.2.3-",
        "1.2.3+",
        "1.2.3+a+b",
        "1.2.3-a..b",
        "1.2.3-ä",
        "1.2.3\n",
    ] {
        assert_eq!(eval(p, "Valid", vec![txt(invalid)]), Value::Bool(false));
        assert_std_error(eval(p, "Parse", vec![txt(invalid)]));
        assert_std_error(eval(p, "Compare", vec![txt("1.0.0"), txt(invalid)]));
    }
}

#[test]
fn statistics_integer_samples_and_extremes() {
    let p = "std/statistics";
    for (name, sample, expected) in [
        ("Mean", vec![1, 2, 3], 2.0),
        ("Median", vec![3, 1, 2], 2.0),
        ("Median", vec![i64::MAX, i64::MIN], -0.5),
        ("Mean", vec![i64::MAX, i64::MIN], -0.5),
        ("Variance", vec![i64::MAX - 1, i64::MAX], 0.25),
        ("Variance", vec![1, 3], 1.0),
        ("StandardDeviation", vec![1, 3], 1.0),
        ("StandardDeviation", vec![7], 0.0),
    ] {
        assert_eq!(
            eval(p, name, vec![ints(&sample)]),
            pair(Value::float(expected).unwrap(), None)
        );
    }
    for name in ["Mean", "Median", "Variance", "StandardDeviation"] {
        assert_std_error(eval(p, name, vec![ints(&[])]));
        let (id, _) = stdlib::named(p, name).unwrap();
        let mut stack = vec![ints(&[1, 2, 3])];
        let expected = eval(p, name, stack.clone());
        stdlib::execute(id, &mut stack).unwrap();
        assert_eq!(stack, vec![expected]);
    }
}

#[test]
fn url_component_codec_and_bounds() {
    let p = "std/url";
    assert_eq!(
        eval(p, "EncodeComponent", vec![txt("a+b /ö")]),
        pair(txt("a%2Bb%20%2F%C3%B6"), None)
    );
    assert_eq!(
        eval(p, "DecodeComponent", vec![txt("a%2bb%20%2f%c3%b6")]),
        pair(txt("a+b /ö"), None)
    );
    assert_eq!(
        eval(p, "EncodeComponent", vec![txt("AZaz09-._~")]),
        pair(txt("AZaz09-._~"), None)
    );
    assert_eq!(
        eval(p, "DecodeComponent", vec![txt("%252F+%00")]),
        pair(txt("%2F+\0"), None)
    );
    for malformed in ["%", "%A", "%zz", "%FF", "%C0%AF", "%ED%A0%80"] {
        assert_std_error(eval(p, "DecodeComponent", vec![txt(malformed)]));
    }
    let (id, _) = stdlib::named(p, "EncodeComponent").unwrap();
    let mut stack = vec![txt(&" ".repeat(30_000))];
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(unpair(stack.pop().unwrap()), txt(&"%20".repeat(30_000)));
}

#[test]
fn repeat_bounds_do_not_depend_on_pointer_width() {
    let _budget = limits::Allowance::new(65_535);
    for n in [65_536, 4_294_967_296, i64::MAX] {
        let (id, _) = stdlib::named("std/strings", "Repeat").unwrap();
        let mut stack = vec![txt("x"), Value::Int(n)];
        stdlib::execute(id, &mut stack).unwrap();
        assert_eq!(
            stack.pop().unwrap(),
            pair(txt(""), Some("memory budget exceeded"))
        );
    }
}

fn float_values(values: &[f64]) -> Value {
    Value::make(
        Type::Slice(Arc::new(Type::Float64)),
        values
            .iter()
            .copied()
            .map(|x| Value::float(x).unwrap())
            .collect(),
    )
    .unwrap()
}

#[test]
fn color_conversions_and_bounds() {
    let p = "std/color";
    assert_eq!(
        eval(p, "ParseHex", vec![txt("#F00")]),
        pair(float_values(&[1.0, 0.0, 0.0, 1.0]), None)
    );
    assert_eq!(
        eval(p, "ToHex", vec![float_values(&[1.0, 0.0, 0.0, 1.0])]),
        pair(txt("#FF0000FF"), None)
    );
    assert_eq!(
        eval(p, "RgbToHsl", vec![float_values(&[1.0, 0.0, 0.0])]),
        pair(float_values(&[0.0, 1.0, 0.5]), None)
    );
    assert_eq!(
        eval(p, "HslToRgb", vec![float_values(&[120.0, 1.0, 0.5])]),
        pair(float_values(&[0.0, 1.0, 0.0]), None)
    );
    assert_eq!(
        eval(
            p,
            "Interpolate",
            vec![
                float_values(&[0.0, 0.0, 0.0]),
                float_values(&[1.0, 1.0, 1.0]),
                Value::float(0.5).unwrap()
            ]
        ),
        pair(float_values(&[0.5, 0.5, 0.5]), None)
    );
    assert_eq!(
        eval(
            p,
            "Contrast",
            vec![
                float_values(&[0.0, 0.0, 0.0]),
                float_values(&[1.0, 1.0, 1.0])
            ]
        ),
        pair(Value::float(21.0).unwrap(), None)
    );
    for s in ["ff0000", "#GGG", "#12", "#ü00"] {
        assert_std_error(eval(p, "ParseHex", vec![txt(s)]));
    }
    assert_std_error(eval(p, "ToHex", vec![float_values(&[1.1, 0.0, 0.0])]));
}

#[test]
fn geometry_operations_and_invalid_shapes() {
    let p = "std/geometry";
    let a = float_values(&[0.0, 0.0]);
    let b = float_values(&[3.0, 4.0]);
    assert_eq!(
        eval(p, "Distance", vec![a.clone(), b.clone()]),
        pair(Value::float(5.0).unwrap(), None)
    );
    assert_eq!(
        eval(p, "Length", vec![b.clone()]),
        pair(Value::float(5.0).unwrap(), None)
    );
    assert_eq!(
        eval(p, "Dot", vec![b.clone(), b.clone()]),
        pair(Value::float(25.0).unwrap(), None)
    );
    assert_eq!(
        eval(
            p,
            "Cross",
            vec![float_values(&[1.0, 0.0]), float_values(&[0.0, 1.0])]
        ),
        pair(Value::float(1.0).unwrap(), None)
    );
    assert_eq!(
        eval(p, "Add", vec![a.clone(), b.clone()]),
        pair(b.clone(), None)
    );
    assert_eq!(
        eval(p, "Sub", vec![b.clone(), b.clone()]),
        pair(a.clone(), None)
    );
    assert_eq!(
        eval(p, "Scale", vec![b.clone(), Value::float(2.0).unwrap()]),
        pair(float_values(&[6.0, 8.0]), None)
    );
    assert_eq!(
        eval(p, "Normalize", vec![float_values(&[0.0, 2.0])]),
        pair(float_values(&[0.0, 1.0]), None)
    );
    assert_std_error(eval(p, "Normalize", vec![a.clone()]));
    let r = float_values(&[0.0, 0.0, 2.0, 2.0]);
    let other = float_values(&[2.0, 1.0, 3.0, 2.0]);
    assert_eq!(
        eval(p, "Intersection", vec![r.clone(), other.clone()]),
        pair(float_values(&[2.0, 1.0, 0.0, 1.0]), None)
    );
    assert_eq!(
        eval(p, "Collides", vec![r.clone(), other]),
        pair(Value::Bool(true), None)
    );
    assert_eq!(
        eval(p, "Contains", vec![r.clone(), a]),
        pair(Value::Bool(true), None)
    );
    assert_eq!(
        eval(p, "Collides", vec![r, float_values(&[3.0, 3.0, 1.0, 1.0])]),
        pair(Value::Bool(false), None)
    );
    assert_eq!(
        eval(p, "Length", vec![float_values(&[1e101, 0.0])]),
        pair(Value::float(1e101).unwrap(), None)
    );
    assert_std_error(eval(
        p,
        "Scale",
        vec![float_values(&[1e308, 0.0]), Value::float(2.0).unwrap()],
    ));
}

#[test]
fn deterministic_random_vectors_and_bounds() {
    let p = "std/random";
    let n = |x| Value::Int(x);
    assert_eq!(
        eval(p, "Next", vec![n(0), n(0)]),
        pair(n(-2152535657050944081), None)
    );
    assert_eq!(
        eval(p, "Next", vec![n(0), n(1)]),
        pair(n(7960286522194355700), None)
    );
    let a = eval(p, "Float", vec![n(7), n(3)]);
    assert_eq!(a, eval(p, "Float", vec![n(7), n(3)]));
    if let Value::Tuple(_, items) = a {
        if let Value::Float64(bits) = &items[0] {
            assert!((0.0..1.0).contains(&f64::from_bits(*bits)));
        } else {
            panic!("expected float");
        }
    } else {
        panic!("expected result");
    }
    for i in 0..32 {
        assert_eq!(
            eval(p, "Range", vec![n(42), n(i), n(-1), n(0)]),
            pair(n(-1), None)
        );
    }
    assert_std_error(eval(p, "Next", vec![n(0), n(-1)]));
    assert_std_error(eval(p, "Range", vec![n(0), n(0), n(5), n(5)]));
    let wide = eval(p, "Range", vec![n(17), n(8), n(i64::MIN), n(i64::MAX)]);
    assert_eq!(
        wide,
        eval(p, "Range", vec![n(17), n(8), n(i64::MIN), n(i64::MAX)])
    );
    assert_eq!(wide.ty(), pair(n(0), None).ty());
}

#[test]
fn bigint_arithmetic_and_limits() {
    let p = "std/bigint";
    for (name, a, b, want) in [
        (
            "Add",
            "999999999999999999999",
            "1",
            "1000000000000000000000",
        ),
        ("Sub", "0", "1", "-1"),
        ("Mul", "12345678901234567890", "9", "111111110111111111010"),
        ("Div", "-7", "3", "-2"),
        ("Mod", "-7", "3", "-1"),
    ] {
        assert_eq!(eval(p, name, vec![txt(a), txt(b)]), pair(txt(want), None));
    }
    assert_eq!(
        eval(p, "Normalize", vec![txt("-000")]),
        pair(txt("0"), None)
    );
    assert_eq!(eval(p, "Negate", vec![txt("-42")]), pair(txt("42"), None));
    assert_eq!(eval(p, "Abs", vec![txt("-42")]), pair(txt("42"), None));
    assert_eq!(
        eval(p, "Compare", vec![txt("-10"), txt("-2")]),
        pair(Value::Int(-1), None)
    );
    assert_eq!(
        eval(p, "Pow", vec![txt("2"), Value::Int(100)]),
        pair(txt("1267650600228229401496703205376"), None)
    );
    assert_std_error(eval(p, "Div", vec![txt("1"), txt("0")]));
    assert_std_error(eval(p, "Pow", vec![txt("2"), Value::Int(-1)]));
    assert_eq!(
        eval(p, "Pow", vec![txt("-1"), Value::Int(4097)]),
        pair(txt("-1"), None)
    );
    assert_eq!(
        eval(p, "Pow", vec![txt("0"), Value::Int(i64::MAX)]),
        pair(txt("0"), None)
    );
    assert_std_error(eval(p, "Pow", vec![txt("2"), Value::Int(5000)]));
    let (id, _) = stdlib::named(p, "Normalize").unwrap();
    let mut stack = vec![txt(&"9".repeat(1025))];
    stdlib::execute(id, &mut stack).unwrap();
    assert_std_error(stack.pop().unwrap());
}

#[test]
fn regex_operations_and_rejection() {
    let p = "std/regex";
    assert_eq!(eval(p, "Validate", vec![txt("[a-z]+")]), Value::Bool(true));
    for invalid in ["(", r"(a)\1", "(?=a)"] {
        assert_eq!(eval(p, "Validate", vec![txt(invalid)]), Value::Bool(false));
    }
    assert_eq!(
        eval(p, "Match", vec![txt("^a+$"), txt("aaa")]),
        pair(Value::Bool(true), None)
    );
    assert_eq!(
        eval(p, "Find", vec![txt("[0-9]+"), txt("a12b3")]),
        pair(strings(&["12"]), None)
    );
    assert_eq!(
        eval(p, "Find", vec![txt("z"), txt("a")]),
        pair(strings(&[]), None)
    );
    assert_eq!(
        eval(p, "FindAll", vec![txt("[0-9]+"), txt("a12b3")]),
        pair(strings(&["12", "3"]), None)
    );
    assert_eq!(
        eval(p, "Replace", vec![txt("[0-9]+"), txt("a12b3"), txt("_")]),
        pair(txt("a_b3"), None)
    );
    assert_eq!(
        eval(p, "ReplaceAll", vec![txt("[0-9]+"), txt("a12b3"), txt("_")]),
        pair(txt("a_b_"), None)
    );
    assert_eq!(
        eval(p, "Split", vec![txt("[,;]"), txt("a,b;c")]),
        pair(strings(&["a", "b", "c"]), None)
    );
    assert_eq!(
        eval(p, "Capture", vec![txt("(a)(b)?"), txt("a")]),
        pair(strings(&["a", "a", ""]), None)
    );
    assert_eq!(
        eval(p, "ReplaceAll", vec![txt("(a)"), txt("aa"), txt("${1}!")]),
        pair(txt("a!a!"), None)
    );
    assert_std_error(eval(p, "Match", vec![txt("("), txt("a")]));
    let (id, _) = stdlib::named(p, "FindAll").unwrap();
    let mut stack = vec![txt("a"), txt(&"a".repeat(100))];
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(unpair(stack.pop().unwrap()), strings(&vec!["a"; 100]));
    let mut stack = vec![txt("a"), txt(&"a".repeat(2049))];
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(unpair(stack.pop().unwrap()), strings(&vec!["a"; 2049]));
}

#[test]
fn regex_nesting_and_replacement_use_real_capacity() {
    let p = "std/regex";
    let nested = format!("{}a{}", "(".repeat(40), ")".repeat(40));
    assert_eq!(
        crypto_eval(p, "Validate", vec![txt(&nested)]),
        Value::Bool(true)
    );
    assert_eq!(
        unpair(crypto_eval(p, "Match", vec![txt(&nested), txt("a")])),
        Value::Bool(true)
    );

    // The previous multiplication of replacement length by input length
    // rejected this legal result before expanding a single reference.
    let input = format!("{}z", "a".repeat(10_000));
    assert_eq!(
        unpair(crypto_eval(
            p,
            "Replace",
            vec![txt("z"), txt(&input), txt("${missing}!")]
        )),
        txt(&format!("{}!", "a".repeat(10_000)))
    );
    assert_eq!(
        unpair(crypto_eval(
            p,
            "Replace",
            vec![txt("(?P<word>a)"), txt("a"), txt("${word} $$ $word")]
        )),
        txt("a $ a")
    );
}

#[test]
fn regex_result_counts_without_native_costs() {
    let input = txt(&"a".repeat(600));
    let p = "std/regex";
    assert_eq!(
        unpair(crypto_eval(p, "FindAll", vec![txt("a"), input.clone()])),
        strings(&vec!["a"; 600])
    );
    assert_eq!(
        unpair(crypto_eval(p, "Split", vec![txt("a"), input.clone()])),
        strings(&vec![""; 601])
    );
    assert_eq!(
        unpair(crypto_eval(
            p,
            "ReplaceAll",
            vec![txt("a"), input.clone(), txt("b")]
        )),
        txt(&"b".repeat(600))
    );

    let b = build("@use regex \"std/regex\"\nexport fn Evaluate(string input) bool {\n\tstring[] values, error e = regex::FindAll(\"a\", input);\n\treturn e == nil;\n}\n", false, &[], &contracts::Registry::default());
    let mut limits = Limits {
        fuel: 100,
        ..Limits::default()
    };
    limits.memory.task = 128 * 1024;
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert_eq!(
        vm.invoke("Evaluate", &[input]).unwrap(),
        Some(Value::Bool(true))
    );
}

#[test]
fn regex_text_and_capture_capacity() {
    let p = "std/regex";
    // Long pattern source with a short compiled expression; engine size and nesting guards remain.
    let pattern = format!("(?x)#{}\na", "x".repeat(600));
    assert_eq!(
        crypto_eval(p, "Validate", vec![txt(&pattern)]),
        Value::Bool(true)
    );
    assert_eq!(
        unpair(crypto_eval(p, "Match", vec![txt(&pattern), txt("a")])),
        Value::Bool(true)
    );
    let input = "a".repeat(3000);
    assert_eq!(
        unpair(crypto_eval(p, "Find", vec![txt("a+"), txt(&input)])),
        strings(&[input.as_str()])
    );
    let replacement = "b".repeat(3000);
    assert_eq!(
        unpair(crypto_eval(
            p,
            "Replace",
            vec![txt("a"), txt("a"), txt(&replacement)]
        )),
        txt(&replacement)
    );
    let pattern = "(a)".repeat(33);
    let input = "a".repeat(33);
    let mut expected = vec![input.as_str()];
    expected.extend(vec!["a"; 33]);
    assert_eq!(
        unpair(crypto_eval(p, "Capture", vec![txt(&pattern), txt(&input)])),
        strings(&expected)
    );
}

fn unpair(value: Value) -> Value {
    match value {
        Value::Tuple(_, items) => {
            assert_eq!(items[1], Value::Error(None));
            items[0].clone()
        }
        _ => panic!("expected outcome tuple"),
    }
}

fn from_hex(text: &str) -> Value {
    unpair(eval("std/encoding", "HexDecode", vec![txt(text)]))
}

#[test]
fn std_hash_known_answers() {
    let input = bytes(b"abc");
    for (name, expected) in [
        ("Sha256", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        ("Sha384", "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"),
        ("Sha512", "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"),
        ("Sha3_224", "e642824c3f8cf24ad09234ee7d3c766fc9a3a5168d0c94ad73b46fdf"),
        ("Sha3_256", "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"),
        ("Sha3_384", "ec01498288516fc926459f58e2c6ad8df9b473cb0fc08c2596da7cf0e49be4b298d88cea927ac7f539f1edf228376d25"),
        ("Sha3_512", "b751850b1a57168a5693cd924b6b096e08f621827444f70d884f5d0240d2712e10e116e9192af3c91a7ec57647e3934057340b4cf408d5a56592f8274eec53f0"),
        ("Blake2b512", "ba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d17d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923"),
        ("Blake2s256", "508c5e8c327c14e2e1a72ba34eeb452f37458b209ed63a294d999b4c86675982"),
        ("Ripemd160", "8eb208f7e05d987a9b044a8e98c6b087f15a0bfc"),
    ] {
        assert_eq!(eval("std/crypto/hash", name, vec![input.clone()]), from_hex(expected));
    }
    for (name, expected) in [
        (
            "Shake128",
            "5881092dd818bf5cf8a3ddb793fbcba74097d5c526a6d35f97b83351940f2cc8",
        ),
        (
            "Shake256",
            "483366601360a8771c6863080cc4114d8db44530f8f1e1ee4f94ea37e78b5739",
        ),
    ] {
        assert_eq!(
            eval("std/crypto/hash", name, vec![input.clone(), Value::Int(32)]),
            pair(from_hex(expected), None)
        );
        assert_std_error(eval(
            "std/crypto/hash",
            name,
            vec![input.clone(), Value::Int(-1)],
        ));
        let longer = unpair(eval(
            "std/crypto/hash",
            name,
            vec![input.clone(), Value::Int(4097)],
        ));
        let Value::Sequence(_, items) = longer else {
            panic!("expected SHAKE bytes")
        };
        assert_eq!(items.len(), 4097);
        let Value::Sequence(_, prefix) = from_hex(expected) else {
            panic!("expected prefix")
        };
        assert_eq!(&items[..32], &prefix[..]);
        let (id, _) = stdlib::named("std/crypto/hash", name).unwrap();
        let mut stack = vec![input.clone(), Value::Int(4097)];
        stdlib::execute(id, &mut stack).unwrap();
        assert_eq!(unpair(stack.pop().unwrap()).len().unwrap(), 4097);
    }
    let p = "std/crypto/utils";
    assert_eq!(
        eval(p, "ConstantTimeEqual", vec![bytes(b"abc"), bytes(b"abc")]),
        Value::Bool(true)
    );
    assert_eq!(
        eval(p, "ConstantTimeEqual", vec![bytes(b"abc"), bytes(b"abd")]),
        Value::Bool(false)
    );
    assert_eq!(
        eval(p, "ConstantTimeEqual", vec![bytes(b"abc"), bytes(b"ab")]),
        Value::Bool(false)
    );
}

#[test]
fn std_base58check_and_bitcoin_addresses() {
    let address = "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa";
    let payload = from_hex("0062e907b15cbf27d5425399ebf6f0fb50ebb88f18");
    assert_eq!(
        eval("std/encoding", "Base58CheckEncode", vec![payload.clone()]),
        pair(txt(address), None)
    );
    assert_eq!(
        eval("std/encoding", "Base58CheckDecode", vec![txt(address)]),
        pair(payload, None)
    );
    assert_std_error(eval(
        "std/encoding",
        "Base58CheckDecode",
        vec![txt("1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNb")],
    ));
    let p = "std/bitcoin";
    let hash = from_hex("62e907b15cbf27d5425399ebf6f0fb50ebb88f18");
    assert_eq!(
        eval(p, "P2pkhAddress", vec![txt("mainnet"), hash]),
        pair(txt(address), None)
    );
    assert_eq!(
        eval(p, "AddressKind", vec![txt("mainnet"), txt(address)]),
        pair(txt("P2PKH"), None)
    );
    assert_eq!(
        eval(
            p,
            "AddressKind",
            vec![txt("mainnet"), txt("3J98t1WpEZ73CNmQviecrnyiWrnqRhWNLy")]
        ),
        pair(txt("P2SH"), None)
    );
    assert_eq!(
        eval(p, "ValidateAddress", vec![txt("testnet"), txt(address)]),
        Value::Bool(false)
    );
    let program = from_hex("751e76e8199196d454941c45d1b3a323f1433bd6");
    assert_eq!(
        eval(
            p,
            "WitnessAddress",
            vec![txt("mainnet"), Value::Int(0), program]
        ),
        pair(txt("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"), None)
    );
    for (version, size, kind) in [(0, 20, "P2WPKH"), (0, 32, "P2WSH"), (1, 32, "P2TR")] {
        for network in ["mainnet", "testnet", "regtest"] {
            let addr = unpair(eval(
                p,
                "WitnessAddress",
                vec![txt(network), Value::Int(version), bytes(&vec![1; size])],
            ));
            assert_eq!(
                eval(p, "AddressKind", vec![txt(network), addr]),
                pair(txt(kind), None)
            );
        }
    }
    assert_std_error(eval(
        p,
        "WitnessAddress",
        vec![txt("mainnet"), Value::Int(1), bytes(&[0; 20])],
    ));
    assert_eq!(
        eval(
            p,
            "ValidateAddress",
            vec![
                txt("mainnet"),
                txt("bC1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4")
            ]
        ),
        Value::Bool(false)
    );
}

#[test]
fn std_binary_formats_known_vectors_and_malformed_input() {
    let json = r#"{"a":[1,true,null],"b":"é"}"#;
    for (package, hex) in [
        ("std/cbor", "a261618301f5f6616262c3a9"),
        ("std/msgpack", "82a1619301c3c0a162a2c3a9"),
    ] {
        let encoded = from_hex(hex);
        assert_eq!(
            eval(package, "Encode", vec![txt(json)]),
            pair(encoded.clone(), None)
        );
        assert_eq!(
            eval(package, "Decode", vec![encoded]),
            pair(txt(json), None)
        );
        assert_std_error(eval(package, "Encode", vec![txt(r#"{"a":1,"a":2}"#)]));
        assert_std_error(eval(package, "Encode", vec![txt("9223372036854775808")]));
        assert_std_error(eval(package, "Encode", vec![txt("1e999")]));
        for text in [
            "-9223372036854775808",
            "9223372036854775807",
            "1.25",
            "-0.0",
        ] {
            let encoded = unpair(eval(package, "Encode", vec![txt(text)]));
            assert_eq!(
                eval(package, "Decode", vec![encoded]),
                pair(txt(text), None)
            );
        }
    }
    for (package, hex) in [
        ("std/cbor", "9bffffffffffffffff"),
        ("std/cbor", "a2616101616102"),
        ("std/cbor", "f600"),
        ("std/cbor", "9fff"),
        ("std/cbor", "63ff0000"),
        ("std/msgpack", "ddffffffff"),
        ("std/msgpack", "82a16101a16102"),
        ("std/msgpack", "c000"),
        ("std/msgpack", "d903ff0000"),
    ] {
        assert_std_error(eval(package, "Decode", vec![from_hex(hex)]));
    }
}

#[test]
fn std_compression_known_vectors_and_bounded_output() {
    let p = "std/compression";
    let raw = bytes(b"abc");
    let gzip = from_hex("1f8b08000000000002ff4b4c4a0600c241243503000000");
    let deflate = from_hex("4b4c4a0600");
    assert_eq!(
        eval(p, "GzipDecompress", vec![gzip.clone(), Value::Int(3)]),
        pair(raw.clone(), None)
    );
    assert_eq!(
        eval(p, "DeflateDecompress", vec![deflate, Value::Int(3)]),
        pair(raw.clone(), None)
    );
    assert_std_error(eval(p, "GzipDecompress", vec![gzip, Value::Int(2)]));
    for (enc, dec) in [
        ("GzipCompress", "GzipDecompress"),
        ("DeflateCompress", "DeflateDecompress"),
    ] {
        for raw in [bytes(b""), raw.clone(), bytes(&[0; 256])] {
            let compressed = unpair(eval(p, enc, vec![raw.clone()]));
            assert_eq!(
                eval(p, dec, vec![compressed, Value::Int(256)]),
                pair(raw, None)
            );
        }
    }
    assert_std_error(eval(
        p,
        "GzipDecompress",
        vec![
            from_hex("1f8b08000000000002ff4b4c4a06000041243503000000"),
            Value::Int(3),
        ],
    ));
    assert_std_error(eval(
        p,
        "DeflateDecompress",
        vec![from_hex("4b4c4a060000"), Value::Int(3)],
    ));
    let bomb = unpair(eval(p, "DeflateCompress", vec![bytes(&[0; 256])]));
    assert_std_error(eval(p, "DeflateDecompress", vec![bomb, Value::Int(32)]));
    let (id, _) = stdlib::named(p, "GzipCompress").unwrap();
    let mut stack = vec![bytes(b"abc")];
    stdlib::execute(id, &mut stack).unwrap();
    let packed = unpair(stack.pop().unwrap());
    assert_eq!(
        unpair(eval(p, "GzipDecompress", vec![packed, Value::Int(3)])),
        bytes(b"abc")
    );
}

#[test]
fn std_ini_and_html_text_codecs() {
    let p = "std/ini";
    let input = "root=yes\n[app]\nname=Nexa\n";
    let rows = unpair(eval(p, "Decode", vec![txt(input)]));
    assert_eq!(eval(p, "Encode", vec![rows]), pair(txt(input), None));
    assert_std_error(eval(p, "Decode", vec![txt("a=1\na=2")]));
    assert_std_error(eval(p, "Decode", vec![txt("[app]\nx=1\n[app]\ny=2")]));
    assert_eq!(
        eval("std/html", "Escape", vec![txt("<&>\"'")]),
        pair(txt("&lt;&amp;&gt;&quot;&#39;"), None)
    );
    assert_std_error(eval("std/html", "Escape", vec![txt("\0")]));
}

#[test]
fn ini_counts_without_native_costs() {
    let input: String = (0..1100).map(|i| format!("[s{i}]\nx=1\n")).collect();
    let rows = unpair(crypto_eval("std/ini", "Decode", vec![txt(&input)]));
    assert_eq!(rows.len().unwrap(), 1100);
    assert_eq!(
        unpair(crypto_eval("std/ini", "Encode", vec![rows])),
        txt(&input)
    );
    assert_eq!(
        crypto_eval("std/ini", "Validate", vec![txt(&input)]),
        Value::Bool(true)
    );
    assert_eq!(
        unpair(crypto_eval("std/ini", "Normalize", vec![txt(&input)])),
        txt(&input)
    );
    assert_eq!(
        unpair(crypto_eval(
            "std/ini",
            "Get",
            vec![txt(&input), txt("s1099"), txt("x")]
        )),
        txt("1")
    );

    let b = build("@use ini \"std/ini\"\nexport fn Evaluate(string input) bool {\n\treturn ini::Validate(input);\n}\n", false, &[], &contracts::Registry::default());
    let mut limits = Limits {
        fuel: 100,
        ..Limits::default()
    };
    limits.memory.task = 64 * 1024;
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert_eq!(
        vm.invoke("Evaluate", &[txt(&input)]).unwrap(),
        Some(Value::Bool(true))
    );
}

fn archive_files(entries: &[(&str, &[u8])]) -> Value {
    let ty = Type::Map(
        Arc::new(Type::String),
        Arc::new(Type::Slice(Arc::new(Type::Byte))),
    );
    let mut values = Vec::new();
    for (name, data) in entries {
        values.push(txt(name));
        values.push(bytes(data));
    }
    Value::make(ty, values).unwrap()
}

#[test]
fn std_archives_roundtrip_and_limits() {
    let p = "std/archive";
    for (enc, dec) in [("ZipEncode", "ZipDecode"), ("TarEncode", "TarDecode")] {
        for files in [
            archive_files(&[]),
            archive_files(&[("a.txt", b"abc"), ("empty", b"")]),
        ] {
            let raw = unpair(eval(p, enc, vec![files.clone()]));
            assert_eq!(
                eval(p, dec, vec![raw.clone(), Value::Int(3)]),
                pair(files.clone(), None)
            );
            assert_std_error(eval(p, dec, vec![raw.clone(), Value::Int(-1)]));
            assert_eq!(
                crypto_eval(p, dec, vec![raw.clone(), Value::Int(8193)]),
                pair(files.clone(), None)
            );
            assert_eq!(
                eval(p, dec, vec![raw, Value::Int(131_071)]),
                pair(files.clone(), None)
            );
        }
        let raw = unpair(eval(p, enc, vec![archive_files(&[("a", b"abc")])]));
        assert_std_error(eval(p, dec, vec![raw, Value::Int(2)]));
        for name in ["../a", "a/b", "a\\b", "C:a", ".", "NUL.txt", "a.", "é"] {
            assert_std_error(eval(p, enc, vec![archive_files(&[(name, b"x")])]));
        }
        assert_std_error(eval(
            p,
            enc,
            vec![archive_files(&[("A", b"x"), ("a", b"y")])],
        ));
    }
}

#[test]
fn archive_tree_names_support_more_than_eight_segments() {
    let p = "std/archive";
    let name = "a/b/c/d/e/f/g/h/i.txt";
    let files = archive_files(&[(name, b"ok")]);
    for (enc, dec) in [
        ("ZipEncodeTree", "ZipDecodeTree"),
        ("TarEncodeTree", "TarDecodeTree"),
    ] {
        let encoded = unpair(crypto_eval(p, enc, vec![files.clone()]));
        assert_eq!(
            unpair(crypto_eval(p, dec, vec![encoded, Value::Int(2)])),
            files
        );
    }
    assert_std_error(crypto_eval(
        p,
        "ZipEncodeTree",
        vec![archive_files(&[("a/../b", b"x")])],
    ));
}

#[test]
fn ustar_uses_name_and_prefix_fields() {
    let p = "std/archive";
    let flat = "a".repeat(100);
    let files = archive_files(&[(&flat, b"ok")]);
    let raw = unpair(crypto_eval(p, "TarEncode", vec![files.clone()]));
    assert_eq!(
        unpair(crypto_eval(p, "TarDecode", vec![raw, Value::Int(2)])),
        files
    );
    let path = format!("{}/{}", "a".repeat(155), "b".repeat(100));
    let files = archive_files(&[(&path, b"ok")]);
    let raw = unpair(crypto_eval(p, "TarEncodeTree", vec![files.clone()]));
    assert_eq!(
        unpair(crypto_eval(p, "TarDecodeTree", vec![raw, Value::Int(2)])),
        files
    );
    let too_long = "a".repeat(101);
    assert_std_error(crypto_eval(
        p,
        "TarEncode",
        vec![archive_files(&[(&too_long, b"x")])],
    ));
}

#[test]
fn archive_capacity_without_native_costs() {
    let p = "std/archive";
    let names: Vec<_> = (0..40).map(|i| format!("file{i:02}")).collect();
    let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
    let many = archive_files(&entries);
    let payload = vec![42; 18_000];
    let large = archive_files(&[("large", &payload)]);
    for (enc, dec) in [
        ("ZipEncode", "ZipDecode"),
        ("TarEncode", "TarDecode"),
        ("ZipEncodeCompressed", "ZipDecode"),
        ("ZipEncodeTree", "ZipDecodeTree"),
        ("TarEncodeTree", "TarDecodeTree"),
    ] {
        let raw = unpair(crypto_eval(p, enc, vec![many.clone()]));
        assert_eq!(unpair(crypto_eval(p, dec, vec![raw, Value::Int(0)])), many);
        let raw = unpair(crypto_eval(p, enc, vec![large.clone()]));
        assert_eq!(
            unpair(crypto_eval(p, dec, vec![raw.clone(), Value::Int(18_000)])),
            large
        );
        assert_std_error(crypto_eval(p, dec, vec![raw, Value::Int(17_999)]));
    }
    let b = build("@use archive \"std/archive\"\nexport fn Evaluate(map[string, byte[]] input) bool {\n\tbyte[] packed, error e = archive::TarEncode(input);\n\treturn e == nil;\n}\n", false, &[], &contracts::Registry::default());
    let mut limits = Limits {
        fuel: 100,
        ..Limits::default()
    };
    limits.memory.task = 8 * 1024 * 1024;
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert_eq!(
        vm.invoke("Evaluate", &[large]).unwrap(),
        Some(Value::Bool(true))
    );
}

#[test]
fn std_zip_reference_and_corrupted_headers() {
    let p = "std/archive";
    // Python zipfile, ZIP_DEFLATED, a.txt = abc.
    let raw = from_hex("504b030414000000080000002100c2412435050000000300000005000000612e7478744b4c4a0600504b0102140314000000080000002100c24124350500000003000000050000000000000000000000800100000000612e747874504b0506000000000100010033000000280000000000");
    assert_eq!(
        eval(p, "ZipDecode", vec![raw.clone(), Value::Int(3)]),
        pair(archive_files(&[("a.txt", b"abc")]), None)
    );
    assert_std_error(eval(p, "ZipDecode", vec![raw, Value::Int(2)]));
    let raw = unpair(eval(
        p,
        "ZipEncode",
        vec![archive_files(&[("a.txt", b"abc")])],
    ));
    let Value::Sequence(_, data) = raw else {
        panic!("expected bytes")
    };
    let original: Vec<u8> = data
        .iter()
        .map(|v| match v {
            Value::Byte(n) => *n,
            _ => panic!("expected byte"),
        })
        .collect();
    for pos in [0, 14, 18, 30, 35, original.len() - 1] {
        let mut bad = original.clone();
        bad[pos] ^= 1;
        assert_std_error(eval(p, "ZipDecode", vec![bytes(&bad), Value::Int(3)]));
    }
    for n in 0..original.len() {
        assert_std_error(eval(
            p,
            "ZipDecode",
            vec![bytes(&original[..n]), Value::Int(3)],
        ));
    }
}

#[test]
fn std_tar_rejects_bad_checksum_padding_and_truncation() {
    let p = "std/archive";
    let raw = unpair(eval(
        p,
        "TarEncode",
        vec![archive_files(&[("a.txt", b"abc")])],
    ));
    let Value::Sequence(_, data) = raw else {
        panic!("expected bytes")
    };
    let original: Vec<u8> = data
        .iter()
        .map(|v| match v {
            Value::Byte(n) => *n,
            _ => panic!("expected byte"),
        })
        .collect();
    for pos in [0, 148, 156, 515, original.len() - 1] {
        let mut bad = original.clone();
        bad[pos] ^= 1;
        assert_std_error(eval(p, "TarDecode", vec![bytes(&bad), Value::Int(3)]));
    }
    for n in [0, 511, 512, 1024, 1536, original.len() - 1] {
        assert_std_error(eval(
            p,
            "TarDecode",
            vec![bytes(&original[..n]), Value::Int(3)],
        ));
    }
    let (id, _) = stdlib::named(p, "TarDecode").unwrap();
    let mut stack = vec![bytes(&original), Value::Int(3)];
    let expected = eval(p, "TarDecode", stack.clone());
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(stack, vec![expected]);
}

#[test]
fn std_expensive_operations_do_not_charge_native_fuel() {
    for (p, name, args) in [
        ("std/crypto/hash", "Sha256", vec![bytes(b"abc")]),
        (
            "std/crypto/hash",
            "Shake128",
            vec![bytes(b"abc"), Value::Int(64)],
        ),
        ("std/compression", "GzipCompress", vec![bytes(b"abc")]),
        ("std/cbor", "Encode", vec![txt("null")]),
    ] {
        let (id, _) = stdlib::named(p, name).unwrap();
        let mut stack = args.clone();
        let expected = eval(p, name, args);
        stdlib::execute(id, &mut stack).unwrap();
        assert_eq!(stack, vec![expected]);
    }
}

#[test]
fn std_bitcoin_wif_known_vectors_and_invalid_inputs() {
    // Public test scalar 1; never use this key to hold funds.
    let p = "std/bitcoin";
    let key = from_hex("0000000000000000000000000000000000000000000000000000000000000001");
    for (network, compressed, wif) in [
        (
            "mainnet",
            false,
            "5HpHagT65TZzG1PH3CSu63k8DbpvD8s5ip4nEB3kEsreAnchuDf",
        ),
        (
            "mainnet",
            true,
            "KwDiBf89QgGbjEhKnhXJuH7LrciVrZi3qYjgd9M7rFU73sVHnoWn",
        ),
        (
            "testnet",
            false,
            "91avARGdfge8E4tZfYLoxeJ5sGBdNJQH4kvjJoQFacbgwmaKkrx",
        ),
        (
            "regtest",
            true,
            "cMahea7zqjxrtgAbB7LSGbcQUr1uX1ojuat9jZodMN87JcbXMTcA",
        ),
    ] {
        assert_eq!(
            eval(
                p,
                "WifEncode",
                vec![txt(network), key.clone(), Value::Bool(compressed)]
            ),
            pair(txt(wif), None)
        );
        assert_eq!(
            eval(
                p,
                "WifDecode",
                vec![txt(network), txt(wif), Value::Bool(compressed)]
            ),
            pair(key.clone(), None)
        );
        assert_std_error(eval(
            p,
            "WifDecode",
            vec![txt(network), txt(wif), Value::Bool(!compressed)],
        ));
        let wrong_network = if network == "mainnet" {
            "testnet"
        } else {
            "mainnet"
        };
        assert_std_error(eval(
            p,
            "WifDecode",
            vec![txt(wrong_network), txt(wif), Value::Bool(compressed)],
        ));
        let mut tampered = wif.to_owned();
        tampered.pop();
        tampered.push('0');
        assert_std_error(eval(
            p,
            "WifDecode",
            vec![txt(network), txt(&tampered), Value::Bool(compressed)],
        ));
    }
    let highest = from_hex("fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364140");
    let highest_wif = unpair(eval(
        p,
        "WifEncode",
        vec![txt("mainnet"), highest.clone(), Value::Bool(true)],
    ));
    assert_eq!(
        eval(
            p,
            "WifDecode",
            vec![txt("mainnet"), highest_wif, Value::Bool(true)]
        ),
        pair(highest, None)
    );
    for invalid in [
        bytes(&[0; 32]),
        bytes(&[1; 31]),
        bytes(&[1; 33]),
        from_hex("fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141"),
        bytes(&[255; 32]),
    ] {
        assert_std_error(eval(
            p,
            "WifEncode",
            vec![txt("mainnet"), invalid, Value::Bool(true)],
        ));
    }
    // A valid checksum is insufficient: the private scalar and marker must be valid too.
    let mut payload = vec![0x80];
    payload.extend_from_slice(&[0; 32]);
    payload.push(1);
    let invalid_wif = unpair(eval(
        "std/encoding",
        "Base58CheckEncode",
        vec![bytes(&payload)],
    ));
    assert_std_error(eval(
        p,
        "WifDecode",
        vec![txt("mainnet"), invalid_wif, Value::Bool(true)],
    ));
    payload[32] = 1;
    payload[33] = 2;
    let invalid_wif = unpair(eval(
        "std/encoding",
        "Base58CheckEncode",
        vec![bytes(&payload)],
    ));
    assert_std_error(eval(
        p,
        "WifDecode",
        vec![txt("mainnet"), invalid_wif, Value::Bool(true)],
    ));
}

#[test]
fn std_bitcoin_wallet_paths_and_limits() {
    let p = "std/bitcoin";
    let hardened = 1i64 << 31;
    for purpose in [44, 49, 84, 86] {
        for (network, coin) in [("mainnet", 0), ("testnet", 1), ("regtest", 1)] {
            let path = format!("m/{purpose}'/{coin}'/0'/1/7");
            assert_eq!(
                eval(
                    p,
                    "WalletPath",
                    vec![
                        txt(network),
                        Value::Int(purpose),
                        Value::Int(0),
                        Value::Int(1),
                        Value::Int(7)
                    ]
                ),
                pair(txt(&path), None)
            );
            assert_eq!(
                eval(p, "ParseDerivationPath", vec![txt(&path)]),
                pair(
                    ints(&[purpose + hardened, coin + hardened, hardened, 1, 7]),
                    None
                )
            );
        }
    }
    assert_eq!(
        eval(p, "ParseDerivationPath", vec![txt("m")]),
        pair(ints(&[]), None)
    );
    assert_eq!(
        eval(
            p,
            "ParseDerivationPath",
            vec![txt("m/2147483647h/2147483647")]
        ),
        pair(ints(&[4294967295, 2147483647]), None)
    );
    for bad in [
        "",
        "M/1",
        "m/",
        "m//1",
        "m/01",
        "m/-1",
        "m/+1",
        "m/2147483648",
        "m/1H",
        "m/1''",
        "m/1/",
        "m/１",
    ] {
        assert_std_error(eval(p, "ParseDerivationPath", vec![txt(bad)]));
    }
    let depth = format!("m{}", "/0".repeat(255));
    assert_eq!(
        eval(p, "ParseDerivationPath", vec![txt(&depth)]),
        pair(ints(&[0; 255]), None)
    );
    assert_std_error(eval(
        p,
        "ParseDerivationPath",
        vec![txt(&format!("{depth}/0"))],
    ));
    for (purpose, account, change, index) in [
        (43, 0, 0, 0),
        (44, -1, 0, 0),
        (44, hardened, 0, 0),
        (44, 0, 2, 0),
        (44, 0, 0, hardened),
    ] {
        assert_std_error(eval(
            p,
            "WalletPath",
            vec![
                txt("mainnet"),
                Value::Int(purpose),
                Value::Int(account),
                Value::Int(change),
                Value::Int(index),
            ],
        ));
    }
    let (id, _) = stdlib::named(p, "ParseDerivationPath").unwrap();
    let mut stack = vec![txt("m/1")];
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(stack, vec![pair(ints(&[1]), None)]);
}

#[test]
fn wallet_crypto_and_pqc_execute_through_vm() {
    let b = build(
        include_str!("fixtures/stdlib-extended.nxsh"),
        false,
        &[],
        &contracts::Registry::default(),
    );
    let mut vm = Vm::new(
        Program::link(&b, &[]).unwrap(),
        Limits {
            fuel: 40_000_000,
            ..Limits::default()
        },
    )
    .unwrap();
    for name in [
        "StdEd25519",
        "StdTaproot",
        "StdCryptoUtils",
        "StdWalletFormats",
        "StdBitcoinWalletCrypto",
        "StdMlKem",
        "StdMlDsa",
        "StdSlhDsa",
        "StdHybrid",
    ] {
        assert_eq!(
            vm.invoke(name, &[]).unwrap(),
            Some(Value::Bool(true)),
            "{name}"
        );
    }
}

#[test]
fn bip32_reference_and_public_derivation() {
    let p = "std/bitcoin";
    let seed = from_hex("000102030405060708090a0b0c0d0e0f");
    let master = unpair(eval(
        p,
        "DerivePrivate",
        vec![txt("mainnet"), seed.clone(), txt("m")],
    ));
    assert_eq!(
        unpair(eval(
            p,
            "ExtendedPrivateScalar",
            vec![txt("mainnet"), master.clone()]
        )),
        from_hex("e8f32e723decf4051aefac8e2c93c9c5b214313817cdb01a1494b917c8436b35")
    );
    let pubkey = unpair(eval(p, "Neuter", vec![txt("mainnet"), master.clone()]));
    let public_child = unpair(eval(
        p,
        "DerivePublic",
        vec![txt("mainnet"), pubkey.clone(), txt("0/1")],
    ));
    let private_child = unpair(eval(
        p,
        "DerivePrivate",
        vec![txt("mainnet"), seed, txt("m/0/1")],
    ));
    assert_eq!(
        public_child,
        unpair(eval(p, "Neuter", vec![txt("mainnet"), private_child]))
    );
    assert_std_error(eval(
        p,
        "DerivePublic",
        vec![txt("mainnet"), pubkey, txt("0'")],
    ));
    assert_std_error(eval(p, "Neuter", vec![txt("testnet"), master]));
    assert_eq!(eval(p, "MnemonicValid", vec![txt("en"), txt("abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon")]), Value::Bool(false));
}

#[test]
fn x25519_rfc7748_and_low_order_rejection() {
    let p = "std/crypto/x25519";
    let alice = from_hex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
    let bob = from_hex("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
    assert_eq!(
        unpair(eval(p, "PublicKey", vec![alice.clone()])),
        from_hex("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a")
    );
    assert_eq!(
        unpair(eval(p, "SharedSecret", vec![alice.clone(), bob])),
        from_hex("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742")
    );
    assert_std_error(eval(p, "SharedSecret", vec![alice, bytes(&[0; 32])]));
}

#[test]
fn crypto_key_generation_has_no_native_fuel_charge() {
    let (id, _) = stdlib::named("std/crypto/pqc/slhdsa", "KeyGen").unwrap();
    let mut stack = vec![];
    stdlib::execute(id, &mut stack).unwrap();
    let keys = unpair(stack.pop().unwrap());
    let Value::Sequence(_, items) = keys else {
        panic!("expected key pair")
    };
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].len().unwrap(), 32);
    assert_eq!(items[1].len().unwrap(), 64);
    assert!(stack.is_empty());
}

#[test]
fn ed25519_rfc8032_and_rejections() {
    let p = "std/crypto/ed25519";
    let seed = from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
    let pk = from_hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
    let sig = from_hex("e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b");
    assert_eq!(unpair(eval(p, "PublicKey", vec![seed.clone()])), pk);
    assert_eq!(unpair(eval(p, "Sign", vec![seed, bytes(&[])])), sig);
    assert_eq!(
        eval(p, "Verify", vec![pk.clone(), bytes(&[]), sig.clone()]),
        Value::Bool(true)
    );
    assert_eq!(
        eval(p, "Verify", vec![pk.clone(), bytes(&[1]), sig]),
        Value::Bool(false)
    );
    assert_eq!(
        eval(p, "Verify", vec![pk, bytes(&[]), bytes(&[0; 63])]),
        Value::Bool(false)
    );
    assert_std_error(eval(p, "PublicKey", vec![bytes(&[0; 31])]));
    let key = unpair(eval(p, "GeneratePrivate", vec![]));
    let pk = unpair(eval(p, "PublicKey", vec![key.clone()]));
    let sig = unpair(eval(p, "Sign", vec![key, bytes(&[1, 2])]));
    assert_eq!(
        eval(p, "Verify", vec![pk, bytes(&[1, 2]), sig]),
        Value::Bool(true)
    );
}

#[test]
fn taproot_bip86_and_wallet_derivation() {
    let p = "std/bitcoin";
    let internal = from_hex("cc8a4bc64d897bddc5fbc2f670f7a8ba0b386779106cf1223c6fc5d7cd6fc115");
    let output = from_hex("a60869f0dbcf1dc659c9cecbaf8050135ea9e8cdc487053f1dc6880949dc684c");
    assert_eq!(
        unpair(eval(p, "TaprootOutputKey", vec![internal, bytes(&[])])),
        output
    );
    let scalar = from_hex("0000000000000000000000000000000000000000000000000000000000000001");
    let internal = unpair(eval(p, "SchnorrPublicKey", vec![scalar.clone()]));
    let root = bytes(&[7; 32]);
    let output = unpair(eval(
        p,
        "TaprootOutputKey",
        vec![internal.clone(), root.clone()],
    ));
    let tweaked = unpair(eval(p, "TaprootPrivateKey", vec![scalar, root]));
    assert_eq!(unpair(eval(p, "SchnorrPublicKey", vec![tweaked])), output);
    assert_std_error(eval(p, "TaprootOutputKey", vec![internal, bytes(&[1])]));
    assert_std_error(eval(
        p,
        "TaprootOutputKey",
        vec![bytes(&[255; 32]), bytes(&[])],
    ));
    let seed = from_hex("000102030405060708090a0b0c0d0e0f");
    let master = unpair(eval(
        p,
        "DerivePrivate",
        vec![txt("mainnet"), seed.clone(), txt("m")],
    ));
    let child = unpair(eval(
        p,
        "DeriveChildPrivate",
        vec![txt("mainnet"), master, txt("0'/1")],
    ));
    assert_eq!(
        child,
        unpair(eval(
            p,
            "DerivePrivate",
            vec![txt("mainnet"), seed, txt("m/0'/1")]
        ))
    );
}

#[test]
fn wallet_paths_and_passphrases_use_format_bounds() {
    let p = "std/bitcoin";
    let seed = bytes(&[1; 16]);
    let deep = format!("m{}", "/0".repeat(33));
    let child = unpair(crypto_eval(
        p,
        "DerivePrivate",
        vec![txt("mainnet"), seed.clone(), txt(&deep)],
    ));
    assert!(matches!(child, Value::String(_)));

    let master = unpair(crypto_eval(
        p,
        "DerivePrivate",
        vec![txt("mainnet"), seed, txt("m")],
    ));
    let pubkey = unpair(crypto_eval(
        p,
        "Neuter",
        vec![txt("mainnet"), master.clone()],
    ));
    let relative = format!("{}1234567890", "1234567890/".repeat(36));
    assert!(relative.len() > 384);
    let private = unpair(crypto_eval(
        p,
        "DeriveChildPrivate",
        vec![txt("mainnet"), master, txt(&relative)],
    ));
    let public = unpair(crypto_eval(
        p,
        "DerivePublic",
        vec![txt("mainnet"), pubkey, txt(&relative)],
    ));
    assert!(matches!(private, Value::String(_)));
    assert!(matches!(public, Value::String(_)));

    let mnemonic = format!("{}about", "abandon ".repeat(11));
    let passphrase = "p".repeat(1025);
    let key = unpair(crypto_eval(
        p,
        "MnemonicSeed",
        vec![txt("en"), txt(&mnemonic), txt(&passphrase)],
    ));
    match key {
        Value::Sequence(_, items) => assert_eq!(items.len(), 64),
        _ => panic!("expected BIP-39 seed"),
    };
}

#[test]
fn zeroize_refuses_shared_guest_values() {
    let p = "std/crypto/utils";
    assert_eq!(
        eval(p, "SecureZeroize", vec![bytes(&[1, 2, 3])]),
        Value::Bool(true)
    );
    let shared = bytes(&[1, 2, 3]);
    assert_eq!(
        eval(p, "SecureZeroize", vec![shared.clone()]),
        Value::Bool(false)
    );
    assert_eq!(shared, bytes(&[1, 2, 3]));
    let (id, _) = stdlib::named(p, "SecureZeroize").unwrap();
    let mut stack = vec![bytes(&[1, 2, 3])];
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(stack, vec![Value::Bool(true)]);
}

#[test]
fn wallet_seed_widths_extended_formats_and_address_generation() {
    let p = "std/bitcoin";
    for (network, first, second) in [
        ("mainnet", "ypub", "zpub"),
        ("testnet", "upub", "vpub"),
        ("regtest", "upub", "vpub"),
    ] {
        let master = unpair(eval(
            p,
            "DerivePrivate",
            vec![txt(network), bytes(&[1; 17]), txt("m")],
        ));
        let pubkey = unpair(eval(p, "Neuter", vec![txt(network), master.clone()]));
        let extended = unpair(eval(
            p,
            "ConvertExtendedKey",
            vec![txt(network), pubkey.clone(), Value::Int(49)],
        ));
        let Value::String(ref s) = extended else {
            panic!("expected string");
        };
        assert!(s.starts_with(first));
        let extended = unpair(eval(
            p,
            "ConvertExtendedKey",
            vec![txt(network), extended, Value::Int(84)],
        ));
        let Value::String(ref s) = extended else {
            panic!("expected string");
        };
        assert!(s.starts_with(second));
        assert_eq!(
            unpair(eval(
                p,
                "ConvertExtendedKey",
                vec![txt(network), extended, Value::Int(44)]
            )),
            pubkey.clone()
        );
        let raw = unpair(eval(p, "ExtendedPublicKey", vec![txt(network), pubkey]));
        let secret = unpair(eval(p, "ExtendedPrivateScalar", vec![txt(network), master]));
        assert_eq!(raw, unpair(eval(p, "PublicKey", vec![secret])));
        for (purpose, kind) in [(44, "P2PKH"), (49, "P2SH"), (84, "P2WPKH"), (86, "P2TR")] {
            let addr = unpair(eval(
                p,
                "AddressFromPublicKey",
                vec![txt(network), Value::Int(purpose), raw.clone()],
            ));
            assert_eq!(
                unpair(eval(p, "AddressKind", vec![txt(network), addr])),
                txt(kind)
            );
        }
        for (witness, kind) in [(false, "P2SH"), (true, "P2WSH")] {
            let addr = unpair(eval(
                p,
                "AddressFromScript",
                vec![txt(network), bytes(&[0x51]), Value::Bool(witness)],
            ));
            assert_eq!(
                unpair(eval(p, "AddressKind", vec![txt(network), addr])),
                txt(kind)
            );
        }
    }
    let seed = bytes(&(0u8..17).collect::<Vec<_>>());
    let master = unpair(eval(
        p,
        "DerivePrivate",
        vec![txt("mainnet"), seed, txt("m")],
    ));
    assert_eq!(
        unpair(eval(
            p,
            "ExtendedPrivateScalar",
            vec![txt("mainnet"), master]
        )),
        from_hex("3c262c2e284e00ed6eaccb8ae65ef20f292c6548b6fb00811b36c7457a859464")
    );
    assert_std_error(eval(
        p,
        "DerivePrivate",
        vec![txt("mainnet"), bytes(&[1; 15]), txt("m")],
    ));
    let compressed = from_hex("02cc8a4bc64d897bddc5fbc2f670f7a8ba0b386779106cf1223c6fc5d7cd6fc115");
    assert_eq!(
        unpair(eval(
            p,
            "AddressFromPublicKey",
            vec![txt("mainnet"), Value::Int(86), compressed]
        )),
        txt("bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr")
    );
}

fn crypto_eval(path: &str, name: &str, args: Vec<Value>) -> Value {
    let (id, _) = stdlib::named(path, name).unwrap();
    let mut stack = args;
    stdlib::execute(id, &mut stack).unwrap();
    stack.pop().unwrap()
}

#[test]
fn aead_roundtrip_and_tamper_rejection() {
    for (p, prefix, key_size) in [
        ("std/crypto/aes", "Aes128Gcm", 16),
        ("std/crypto/aes", "Aes256Gcm", 32),
        ("std/crypto/chacha", "ChaCha20Poly1305", 32),
    ] {
        let key = bytes(&vec![7; key_size]);
        let message = bytes(b"message");
        let aad = bytes(b"context");
        let seal = format!("{prefix}Seal");
        let open = format!("{prefix}Open");
        let ciphertext = unpair(crypto_eval(
            p,
            &seal,
            vec![key.clone(), message.clone(), aad.clone()],
        ));
        assert_eq!(
            unpair(crypto_eval(
                p,
                &open,
                vec![key.clone(), ciphertext.clone(), aad.clone()]
            )),
            message
        );
        assert_std_error(crypto_eval(
            p,
            &open,
            vec![key.clone(), ciphertext.clone(), bytes(b"wrong")],
        ));
        assert_std_error(crypto_eval(
            p,
            &open,
            vec![bytes(&vec![8; key_size]), ciphertext, aad],
        ));
        assert_std_error(crypto_eval(
            p,
            &seal,
            vec![bytes(&[0; 8]), message, bytes(&[])],
        ));
    }
}

#[test]
fn hmac_hkdf_and_blake3_known_answers() {
    let key = bytes(&[0x0b; 20]);
    let msg = bytes(b"Hi There");
    let h = "std/crypto/hmac";
    let tag = unpair(eval(h, "Sha256", vec![key.clone(), msg.clone()]));
    assert_eq!(
        tag,
        from_hex("b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7")
    );
    assert_eq!(
        unpair(eval(h, "VerifySha256", vec![key.clone(), msg, tag.clone()])),
        Value::Bool(true)
    );
    assert_eq!(
        unpair(eval(h, "VerifySha256", vec![key, bytes(b"bad"), tag])),
        Value::Bool(false)
    );
    assert_eq!(
        unpair(eval(
            "std/crypto/kdf",
            "HkdfSha256",
            vec![
                bytes(&[0x0b; 22]),
                from_hex("000102030405060708090a0b0c"),
                from_hex("f0f1f2f3f4f5f6f7f8f9"),
                Value::Int(42)
            ]
        )),
        from_hex(
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
        )
    );
    assert_eq!(
        eval("std/crypto/hash", "Blake3", vec![bytes(&[])]),
        from_hex("af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262")
    );
}

#[test]
fn password_kdf_known_answers_without_native_fuel() {
    let p = "std/crypto/kdf";
    let args = vec![bytes(b"password"), bytes(b"0123456789abcdef")];
    for (name, expected) in [
        (
            "Pbkdf2Sha256",
            "996d7c90f74a4a169cf7adef42b06848f7d1bac3e568d1cc94d4f79be1ee0263",
        ),
        (
            "Argon2id",
            "d2ab07b39ef7f8b806227cd86fbb11aa5393066a98e17eacacd126eb26e9276d",
        ),
    ] {
        let (id, _) = stdlib::named(p, name).unwrap();
        let mut stack = args.clone();
        stdlib::execute(id, &mut stack).unwrap();
        assert_eq!(unpair(stack.pop().unwrap()), from_hex(expected));

        assert_std_error(crypto_eval(
            p,
            name,
            vec![bytes(b"password"), bytes(b"short")],
        ));
    }
}

#[test]
fn ec_sign_exchange_and_key_format_roundtrip() {
    for (prefix, width) in [("P256", 32), ("P384", 48)] {
        let p = "std/crypto/ecc";
        let k = "std/crypto/keys";
        let mut raw = vec![0; width];
        raw[width - 1] = 1;
        let first = bytes(&raw);
        raw[width - 1] = 2;
        let second = bytes(&raw);
        let pk1 = unpair(crypto_eval(
            p,
            &format!("{prefix}PublicKey"),
            vec![first.clone()],
        ));
        let pk2 = unpair(crypto_eval(
            p,
            &format!("{prefix}PublicKey"),
            vec![second.clone()],
        ));
        let a = unpair(crypto_eval(
            p,
            &format!("{prefix}Ecdh"),
            vec![first.clone(), pk2],
        ));
        let b = unpair(crypto_eval(
            p,
            &format!("{prefix}Ecdh"),
            vec![second, pk1.clone()],
        ));
        assert_eq!(a, b);
        let digest = bytes(&vec![1; width]);
        let sig = unpair(crypto_eval(
            p,
            &format!("{prefix}EcdsaSign"),
            vec![first.clone(), digest.clone()],
        ));
        assert_eq!(
            crypto_eval(
                p,
                &format!("{prefix}EcdsaVerify"),
                vec![pk1.clone(), digest, sig.clone()]
            ),
            Value::Bool(true)
        );
        assert_eq!(
            crypto_eval(
                p,
                &format!("{prefix}EcdsaVerify"),
                vec![pk1, bytes(&vec![2; width]), sig]
            ),
            Value::Bool(false)
        );
        for format in ["Der", "Pem"] {
            let encoded = unpair(crypto_eval(
                k,
                &format!("{prefix}ExportPkcs8{format}"),
                vec![first.clone()],
            ));
            assert_eq!(
                unpair(crypto_eval(
                    k,
                    &format!("{prefix}ImportPkcs8{format}"),
                    vec![encoded]
                )),
                first
            );
        }
        assert_std_error(crypto_eval(
            p,
            &format!("{prefix}PublicKey"),
            vec![bytes(&vec![0; width])],
        ));
    }
}

#[test]
fn jose_rejects_bad_authentication_and_ambiguous_claims() {
    let p = "std/crypto/jwt";
    let key = bytes(&[1; 32]);
    let payload = txt(r#"{"sub":"test"}"#);
    let signed = unpair(crypto_eval(
        p,
        "SignHs256",
        vec![key.clone(), payload.clone()],
    ));
    assert_eq!(
        unpair(crypto_eval(
            p,
            "VerifyHs256",
            vec![key.clone(), signed.clone()]
        )),
        payload
    );
    assert_std_error(crypto_eval(p, "VerifyHs256", vec![bytes(&[2; 32]), signed]));
    assert_std_error(crypto_eval(
        p,
        "SignHs256",
        vec![key.clone(), txt(r#"{"sub":"a","sub":"b"}"#)],
    ));
    assert_std_error(crypto_eval(
        p,
        "VerifyHs256",
        vec![key.clone(), txt("eyJhbGciOiJub25lIn0.e30.")],
    ));
    let raw = bytes(b"confidential");
    let sealed = unpair(crypto_eval(
        p,
        "EncryptDirA256Gcm",
        vec![key.clone(), raw.clone()],
    ));
    assert_eq!(
        unpair(crypto_eval(
            p,
            "DecryptDirA256Gcm",
            vec![key, sealed.clone()]
        )),
        raw
    );
    assert_std_error(crypto_eval(
        p,
        "DecryptDirA256Gcm",
        vec![bytes(&[2; 32]), sealed],
    ));
}

#[test]
fn classical_crypto_runs_through_vm_without_scratch_limit() {
    let b = build(
        include_str!("fixtures/stdlib-extended.nxsh"),
        false,
        &[],
        &contracts::Registry::default(),
    );
    let program = Program::link(&b, &[]).unwrap();
    let mut vm = Vm::new(program, Limits::default()).unwrap();
    for name in [
        "StdAead",
        "StdMacKdf",
        "StdNistCurves",
        "StdJose",
        "StdKeyCodecs",
        "StdJwtPolicy",
        "StdAsymmetricJwt",
        "StdX25519KeyCodecs",
        "StdPbkdf2",
    ] {
        assert_eq!(
            vm.invoke(name, &[]).unwrap(),
            Some(Value::Bool(true)),
            "{name}"
        );
    }
    let (private, public) = rsa_test_keys();
    assert_eq!(
        vm.invoke("StdRsaJose", &[private, public]).unwrap(),
        Some(Value::Bool(true))
    );
    // The logical task cap is independent of native Argon2 scratch allocations.
    let mut limits = Limits::default();
    limits.memory.task = 1024 * 1024;
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert_eq!(
        vm.invoke("StdArgon2", &[]).unwrap(),
        Some(Value::Bool(true))
    );
}

#[test]
fn key_codecs_roundtrip_and_reject_wrong_algorithm() {
    let keys = "std/crypto/keys";
    for (prefix, path, width) in [
        ("P256", "std/crypto/ecc", 32),
        ("P384", "std/crypto/ecc", 48),
        ("Secp256k1", "std/crypto/ecc", 32),
        ("Ed25519", "std/crypto/ed25519", 32),
    ] {
        let mut raw = vec![0; width];
        raw[width - 1] = 1;
        let private = bytes(&raw);
        let public_fn = if prefix == "Ed25519" {
            "PublicKey".to_owned()
        } else {
            format!("{prefix}PublicKey")
        };
        let public = unpair(crypto_eval(path, &public_fn, vec![private.clone()]));
        for (container, value) in [("Pkcs8", private.clone()), ("Spki", public)] {
            for encoding in ["Der", "Pem"] {
                let export = format!("{prefix}Export{container}{encoding}");
                let import = format!("{prefix}Import{container}{encoding}");
                let encoded = unpair(crypto_eval(keys, &export, vec![value.clone()]));
                assert_eq!(unpair(crypto_eval(keys, &import, vec![encoded])), value);
                let malformed = if encoding == "Der" {
                    bytes(&[0x30, 0x80])
                } else {
                    txt("not PEM")
                };
                assert_std_error(crypto_eval(keys, &import, vec![malformed]));
            }
        }
    }
    let mut raw = [0; 32];
    raw[31] = 1;
    let der = unpair(crypto_eval(keys, "P256ExportPkcs8Der", vec![bytes(&raw)]));
    assert_std_error(crypto_eval(
        keys,
        "Secp256k1ImportPkcs8Der",
        vec![der.clone()],
    ));
    assert_std_error(crypto_eval(keys, "Ed25519ImportPkcs8Der", vec![der]));
    assert_std_error(crypto_eval(
        keys,
        "Ed25519ExportSpkiDer",
        vec![bytes(&[0; 32])],
    ));
}

#[test]
fn jwt_hmac_profiles_and_authenticated_policy() {
    let p = "std/crypto/jwt";
    let raw = txt(r#"{"iss":"nexa-test","aud":["other","app"],"exp":100,"nbf":10,"iat":9}"#);
    for (algorithm, width, expected) in [
        ("Hs256", 32, "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJuZXhhLXRlc3QiLCJhdWQiOlsib3RoZXIiLCJhcHAiXSwiZXhwIjoxMDAsIm5iZiI6MTAsImlhdCI6OX0.3ZWNyEJCgiWLCuzyu5qghLvSdnNYRb8HgQ8QqYqpuAA"),
        ("Hs384", 48, "eyJhbGciOiJIUzM4NCIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJuZXhhLXRlc3QiLCJhdWQiOlsib3RoZXIiLCJhcHAiXSwiZXhwIjoxMDAsIm5iZiI6MTAsImlhdCI6OX0.KUvfkJpqdh05pMQIL3YXKgHlnQYAmMnxNf8bSBiUZn8mhHcjNc0ypKrXcvqqixtb"),
        ("Hs512", 64, "eyJhbGciOiJIUzUxMiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJuZXhhLXRlc3QiLCJhdWQiOlsib3RoZXIiLCJhcHAiXSwiZXhwIjoxMDAsIm5iZiI6MTAsImlhdCI6OX0.x4cICJpTczbIUsIMCctr6Xt7r59hmqHmEdZ935G7NugrvtXlHM5Y030pLy7OH6Mkcy5Nn_YqbTFU9AcixBpbow"),
    ] {
        let key = bytes(&vec![7; width]);
        let sign = format!("Sign{algorithm}");
        let verify = format!("Verify{algorithm}");
        let policy = format!("Verify{algorithm}Claims");
        let token = unpair(crypto_eval(p, &sign, vec![key.clone(), raw.clone()]));
        assert_eq!(token, txt(expected));
        assert_eq!(unpair(crypto_eval(p, &verify, vec![key.clone(), token.clone()])), raw);
        let args = |iss: &str, aud: &str, now: i64| vec![key.clone(), token.clone(), txt(iss), txt(aud), Value::Int(now)];
        assert_eq!(unpair(crypto_eval(p, &policy, args("nexa-test", "app", 10))), raw);
        for (iss, aud, now) in [("wrong", "app", 10), ("nexa-test", "wrong", 10), ("nexa-test", "app", 100), ("nexa-test", "app", 9), ("nexa-test", "app", -1)] {
            assert_std_error(crypto_eval(p, &policy, args(iss, aud, now)));
        }
        assert_std_error(crypto_eval(p, &sign, vec![bytes(&vec![7; width - 1]), raw.clone()]));
        let other = if algorithm == "Hs256" { "VerifyHs384" } else { "VerifyHs256" };
        assert_std_error(crypto_eval(p, other, vec![bytes(&[7; 64]), token]));
        for invalid in [r#"{"iss":"nexa-test","aud":"app"}"#, r#"{"iss":"nexa-test","aud":"app","exp":10.5}"#, r#"{"iss":"nexa-test","aud":["app",null],"exp":100}"#, r#"{"iss":"nexa-test","aud":"app","exp":100,"iat":50}"#] {
            let t = unpair(crypto_eval(p, &sign, vec![key.clone(), txt(invalid)]));
            assert_std_error(crypto_eval(p, &policy, vec![key.clone(), t, txt("nexa-test"), txt("app"), Value::Int(10)]));
        }
    }
}

#[test]
fn asymmetric_jwt_profiles_and_authenticated_policy() {
    let p = "std/crypto/jwt";
    let claims = txt(r#"{"iss":"nexa-test","aud":"app","exp":100}"#);
    for (profile, package, public_name, width) in [
        ("Es256", "std/crypto/ecc", "P256PublicKey", 32),
        ("Es384", "std/crypto/ecc", "P384PublicKey", 48),
        ("Ed25519", "std/crypto/ed25519", "PublicKey", 32),
    ] {
        let raw: Vec<u8> = (0..width as u8).collect();
        let key = bytes(&raw);
        let public = unpair(crypto_eval(package, public_name, vec![key.clone()]));
        let wrong_public = unpair(crypto_eval(
            package,
            public_name,
            vec![bytes(&vec![2; width])],
        ));
        let sign = format!("Sign{profile}");
        let verify = format!("Verify{profile}");
        let policy = format!("Verify{profile}Claims");
        let token = unpair(crypto_eval(p, &sign, vec![key.clone(), claims.clone()]));
        assert_eq!(
            unpair(crypto_eval(p, &verify, vec![public.clone(), token.clone()])),
            claims
        );
        assert_std_error(crypto_eval(p, &verify, vec![wrong_public, token.clone()]));
        assert_std_error(crypto_eval(p, &sign, vec![bytes(&[0; 31]), claims.clone()]));
        assert_std_error(crypto_eval(
            p,
            "VerifyHs256",
            vec![bytes(&[7; 32]), token.clone()],
        ));
        let args = |now| {
            vec![
                public.clone(),
                token.clone(),
                txt("nexa-test"),
                txt("app"),
                Value::Int(now),
            ]
        };
        assert_eq!(unpair(crypto_eval(p, &policy, args(10))), claims);
        assert_std_error(crypto_eval(p, &policy, args(100)));
        let Value::String(ref encoded) = token else {
            panic!("expected token");
        };
        let (body, signature) = encoded.rsplit_once('.').unwrap();
        let signature = unpair(eval(
            "std/encoding",
            "Base64UrlDecode",
            vec![txt(signature)],
        ));
        let expected_len = if profile == "Es384" { 96 } else { 64 };
        assert_eq!(
            eval("std/bytes", "Len", vec![signature]),
            Value::Int(expected_len)
        );
        assert_std_error(crypto_eval(
            p,
            &verify,
            vec![public.clone(), txt(&format!("{body}.AA"))],
        ));
        if profile == "Ed25519" {
            // Independently generated with Python cryptography using the fixed 00..1f seed.
            assert_eq!(token, txt("eyJhbGciOiJFZDI1NTE5IiwidHlwIjoiSldUIn0.eyJpc3MiOiJuZXhhLXRlc3QiLCJhdWQiOiJhcHAiLCJleHAiOjEwMH0.MsTvFktqUiH-t0bRlQ8UJBbg_0wnsNa1OaCuox-fu6rNW_duQKV6fpu6z_L2keUIe5IkqvdCoQNAG7IaRK3hCw"));
        }
    }
}

#[test]
fn x25519_key_containers_match_external_der_vectors() {
    let p = "std/crypto/keys";
    let raw = from_hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
    let public = unpair(crypto_eval(
        "std/crypto/x25519",
        "PublicKey",
        vec![raw.clone()],
    ));
    let private_der = from_hex("302e020100300506032b656e04220420000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
    let public_der = from_hex(
        "302a300506032b656e0321008f40c5adb68f25624ae5b214ea767a6ec94d829d3d7b5e1ad1ba6f3e2138285f",
    );
    assert_eq!(
        unpair(crypto_eval(p, "X25519ExportPkcs8Der", vec![raw.clone()])),
        private_der
    );
    assert_eq!(
        unpair(crypto_eval(p, "X25519ExportSpkiDer", vec![public.clone()])),
        public_der
    );
    for (prefix, value) in [("Pkcs8", raw), ("Spki", public)] {
        for format in ["Der", "Pem"] {
            let encoded = unpair(crypto_eval(
                p,
                &format!("X25519Export{prefix}{format}"),
                vec![value.clone()],
            ));
            assert_eq!(
                unpair(crypto_eval(
                    p,
                    &format!("X25519Import{prefix}{format}"),
                    vec![encoded]
                )),
                value
            );
        }
    }
    assert_std_error(crypto_eval(p, "Ed25519ImportPkcs8Der", vec![private_der]));
    assert_std_error(crypto_eval(p, "Ed25519ImportSpkiDer", vec![public_der]));
    assert_std_error(crypto_eval(
        p,
        "X25519ExportPkcs8Der",
        vec![bytes(&[0; 31])],
    ));
    assert_std_error(crypto_eval(p, "X25519ImportPkcs8Der", vec![from_hex("3030020100300706032b656e050004220420000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")]));
}

#[test]
fn cryptographic_messages_and_hkdf_use_format_and_algorithm_limits() {
    let key = bytes(&[7; 32]);
    let message = bytes(&vec![9; 20_000]);
    let aad = bytes(b"associated data");
    let sealed = unpair(crypto_eval(
        "std/crypto/aes",
        "Aes256GcmSeal",
        vec![key.clone(), message.clone(), aad.clone()],
    ));
    assert_eq!(
        unpair(crypto_eval(
            "std/crypto/aes",
            "Aes256GcmOpen",
            vec![key.clone(), sealed, aad]
        )),
        message
    );

    let claims = txt(&format!(r#"{{"payload":"{}"}}"#, "a".repeat(9_000)));
    let token = unpair(crypto_eval(
        "std/crypto/jwt",
        "SignHs256",
        vec![key.clone(), claims.clone()],
    ));
    assert_eq!(
        unpair(crypto_eval(
            "std/crypto/jwt",
            "VerifyHs256",
            vec![key.clone(), token]
        )),
        claims
    );

    // RFC 5869: SHA-256 permits 255 * 32 bytes, not just 1024.
    let derived = unpair(crypto_eval(
        "std/crypto/kdf",
        "HkdfSha256",
        vec![
            bytes(&[0x0b; 22]),
            bytes(&[1; 16]),
            bytes(&[2; 16]),
            Value::Int(8_160),
        ],
    ));
    let Value::Sequence(_, derived) = derived else {
        panic!("expected HKDF bytes")
    };
    assert_eq!(derived.len(), 8_160);
    assert_std_error(crypto_eval(
        "std/crypto/kdf",
        "HkdfSha256",
        vec![
            bytes(&[0x0b; 22]),
            bytes(&[1; 16]),
            bytes(&[2; 16]),
            Value::Int(8_161),
        ],
    ));
}

// Public RSA primitives and RSA key codecs are removed, but their IDs stay reserved.
#[test]
fn standalone_rsa_exports_are_absent() {
    assert!(!stdlib::has_package("std/crypto/rsa"));
    for name in [
        "RsaNormalizePkcs8Der",
        "RsaNormalizeSpkiDer",
        "RsaExportPkcs8Pem",
        "RsaImportPkcs8Pem",
        "RsaExportSpkiPem",
        "RsaImportSpkiPem",
    ] {
        assert!(stdlib::named("std/crypto/keys", name).is_none());
    }
    for number in (4701u128..=4710).chain(4801..=4806) {
        let id = Id::new(0x4e45584153544400_0000000000000000 | number).unwrap();
        assert!(stdlib::reserved_id(id));
        assert!(stdlib::lookup(id).is_none());
    }
}

// Publicly distributed test-only RSA key pair; never use in production.
fn rsa_test_keys() -> (Value, Value) {
    (
        bytes(include_bytes!("fixtures/rsa-test-private.der")),
        bytes(include_bytes!("fixtures/rsa-test-public.der")),
    )
}

#[test]
fn rsa_jose_profiles_and_authentication() {
    let p = "std/crypto/jwt";
    let (private, public) = rsa_test_keys();
    let claims = txt(r#"{"iss":"nexa-test","aud":"app","exp":100}"#);
    for profile in ["Ps256", "Ps384", "Ps512"] {
        let token = unpair(crypto_eval(
            p,
            &format!("Sign{profile}"),
            vec![private.clone(), claims.clone()],
        ));
        assert_eq!(
            unpair(crypto_eval(
                p,
                &format!("Verify{profile}"),
                vec![public.clone(), token.clone()]
            )),
            claims
        );
        assert_eq!(
            unpair(crypto_eval(
                p,
                &format!("Verify{profile}Claims"),
                vec![
                    public.clone(),
                    token.clone(),
                    txt("nexa-test"),
                    txt("app"),
                    Value::Int(10)
                ]
            )),
            claims
        );
        assert_std_error(crypto_eval(
            p,
            &format!("Verify{profile}Claims"),
            vec![
                public.clone(),
                token,
                txt("nexa-test"),
                txt("app"),
                Value::Int(100),
            ],
        ));
    }
    let msg = bytes(b"test payload");
    let sealed = unpair(crypto_eval(
        p,
        "EncryptRsaOaep256A256Gcm",
        vec![public, msg.clone()],
    ));
    assert_eq!(
        unpair(crypto_eval(
            p,
            "DecryptRsaOaep256A256Gcm",
            vec![private.clone(), sealed.clone()]
        )),
        msg
    );
    let Value::String(token) = sealed else {
        panic!("expected token")
    };
    let (prefix, _) = token.rsplit_once('.').unwrap();
    assert_std_error(crypto_eval(
        p,
        "DecryptRsaOaep256A256Gcm",
        vec![private, txt(&format!("{prefix}.AA"))],
    ));
}

#[test]
fn document_adapters_reject_unsafe_and_ambiguous_inputs() {
    for (pkg, input) in [
        (
            "std/xml",
            "<!DOCTYPE a [<!ENTITY x SYSTEM 'file:///etc/passwd'>]><a>&x;</a>",
        ),
        ("std/xml", "<a><b></a>"),
        ("std/yaml", "a: &x [1,2]\nb: *x"),
        ("std/yaml", "a: !custom value"),
        ("std/yaml", "a: 1\na: 2"),
        ("std/toml", "a = 1\na = 2"),
    ] {
        assert_eq!(eval(pkg, "Validate", vec![txt(input)]), Value::Bool(false));
    }
    for pkg in ["std/yaml", "std/toml"] {
        assert_std_error(eval(pkg, "Encode", vec![txt(r#"{"a":1,"a":2}"#)]));
    }
    let html = unpair(eval("std/markdown", "ToHtml", vec![txt("<script>alert(1)</script>\n\n[x](javascript:alert%281%29) ![alt](https://example.com/a.png)")]));
    let Value::String(html) = html else {
        panic!("expected text");
    };
    assert!(!html.contains("<script") && !html.contains("javascript:") && !html.contains("<img"));
    let (id, _) = stdlib::named("std/xml", "Parse").unwrap();
    let mut stack = vec![txt("<a/>")];
    let expected = eval("std/xml", "Parse", stack.clone());
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(stack, vec![expected]);
}

#[test]
fn document_adapters_round_trip_supported_profiles() {
    let xml = unpair(eval(
        "std/xml",
        "Parse",
        vec![txt("<a b=\"x&amp;y\">one<b/>two</a>")],
    ));
    let serialized = unpair(eval("std/xml", "Encode", vec![xml.clone()]));
    assert_eq!(unpair(eval("std/xml", "Parse", vec![serialized])), xml);
    let yaml = unpair(eval("std/yaml", "Parse", vec![txt("a: [1, true, 'yes']")]));
    let serialized = unpair(eval("std/yaml", "Encode", vec![yaml.clone()]));
    assert_eq!(unpair(eval("std/yaml", "Parse", vec![serialized])), yaml);
    let toml = unpair(eval(
        "std/toml",
        "Parse",
        vec![txt("a = 1979-05-27T07:32:00Z\n[b]\nc = [1,2]")],
    ));
    let serialized = unpair(eval("std/toml", "Encode", vec![toml.clone()]));
    assert_eq!(unpair(eval("std/toml", "Parse", vec![serialized])), toml);
}

#[test]
fn url_and_uuid_reference_values() {
    let u = "std/url";
    assert_eq!(
        unpair(eval(
            u,
            "Resolve",
            vec![txt("https://example.com/a/b"), txt("../c")]
        )),
        txt("https://example.com/c")
    );
    let query = unpair(eval(u, "ParseQuery", vec![txt("a=1&a=2&b=x+y")]));
    assert_eq!(query, txt(r#"[["a","1"],["a","2"],["b","x y"]]"#));
    assert_eq!(
        unpair(eval(u, "BuildQuery", vec![query])),
        txt("a=1&a=2&b=x%20y")
    );
    assert_std_error(eval(u, "ParseQuery", vec![txt("x=%ff")]));
    assert_std_error(eval(
        u,
        "Resolve",
        vec![txt("https://example.com/"), txt("https://u:p@example.com/")],
    ));
    let uuid = "std/uuid";
    assert_eq!(
        unpair(eval(
            uuid,
            "V5",
            vec![
                txt("6ba7b810-9dad-11d1-80b4-00c04fd430c8"),
                txt("www.example.com")
            ]
        )),
        txt("2ed6657d-e927-568b-95e1-2665a8aea6a2")
    );
    assert_eq!(
        unpair(eval(
            uuid,
            "Timestamp",
            vec![txt("017f22e2-79b0-7cc3-98c4-dc0c0c07398f")]
        )),
        Value::Int(1645557742000)
    );
    assert_std_error(eval(uuid, "V7", vec![Value::Int(-1)]));
}

#[test]
fn markdown_and_url_capacity() {
    let run = |package: &str, name: &str, input: Value| {
        let (id, _) = stdlib::named(package, name).unwrap();
        let mut stack = vec![input];
        stdlib::execute(id, &mut stack).unwrap();
        unpair(stack.pop().unwrap())
    };
    // 400 headings produce more than 1,024 parser events.
    let headings = run(
        "std/markdown",
        "ExtractHeadings",
        txt(&"# x\n\n".repeat(400)),
    );
    let Value::Sequence(_, headings) = headings else {
        panic!("expected headings");
    };
    assert_eq!(headings.len(), 400);
    assert_eq!(
        run("std/markdown", "Escape", txt(&"a".repeat(9000))),
        txt(&"a".repeat(9000))
    );
    let query = vec!["a=b"; 300].join("&");
    let rows = run("std/url", "ParseQuery", txt(&query));
    assert_eq!(run("std/url", "BuildQuery", rows), txt(&query));
    let url = format!("https://example.com/{}", "a".repeat(9000));
    assert_eq!(run("std/url", "Normalize", txt(&url)), txt(&url));
}

#[test]
fn explicit_formatting_and_calendar_bounds() {
    let f = "std/format";
    assert_eq!(
        unpair(eval(
            f,
            "Decimal",
            vec![txt("-1.235"), Value::Int(2), txt("de-DE")]
        )),
        txt("-1,24")
    );
    assert_eq!(
        unpair(eval(
            f,
            "Date",
            vec![
                Value::Int(2024),
                Value::Int(2),
                Value::Int(29),
                txt("de-DE")
            ]
        )),
        txt("29.02.2024")
    );
    assert_std_error(eval(
        f,
        "Date",
        vec![
            Value::Int(2025),
            Value::Int(2),
            Value::Int(29),
            txt("de-DE"),
        ],
    ));
    assert_eq!(
        unpair(eval(f, "Duration", vec![Value::Int(9310)])),
        txt("02:35:10")
    );
    assert_std_error(eval(
        f,
        "Decimal",
        vec![txt("1.25"), Value::Int(2), txt("system")],
    ));
}

#[test]
fn document_packages_execute_through_native_vm() {
    let b = build(
        include_str!("fixtures/stdlib-extended.nxsh"),
        false,
        &[],
        &contracts::Registry::default(),
    );
    let mut vm = Vm::new(
        Program::link(&b, &[]).unwrap(),
        Limits {
            fuel: 1_000_000,
            ..Limits::default()
        },
    )
    .unwrap();
    for name in [
        "StdXml44",
        "StdYaml44",
        "StdToml44",
        "StdMarkdown44",
        "StdUrl44",
        "StdFormat44",
        "StdUuid44",
    ] {
        assert_eq!(
            vm.invoke(name, &[]).unwrap(),
            Some(Value::Bool(true)),
            "{name}"
        );
    }
}

#[test]
fn revision_45_binary_and_calendar_boundaries() {
    let b = "std/binary";
    assert_eq!(
        unpair(eval(b, "WriteI16BE", vec![Value::Int(-2)])),
        bytes(&[255, 254])
    );
    assert_eq!(
        unpair(eval(b, "ReadU64BE", vec![bytes(&[255; 8])])),
        txt("18446744073709551615")
    );
    assert_std_error(eval(b, "ReadF32BE", vec![bytes(&[0x7f, 0x80, 0, 0])]));
    assert_std_error(eval(b, "WriteI8", vec![Value::Int(128)]));
    assert_std_error(eval(b, "ShiftRight", vec![Value::Int(1), Value::Int(-1)]));
    let t = "std/time";
    assert_eq!(
        unpair(eval(
            t,
            "ParseIso8601",
            vec![txt("1970-01-01T01:00:00+01:00")]
        )),
        Value::Int(0)
    );
    assert_std_error(eval(t, "ParseIso8601", vec![txt("2023-02-29T00:00:00Z")]));
    assert_std_error(eval(
        t,
        "AddDays",
        vec![Value::Int(0), Value::Int(i64::MAX)],
    ));
}

#[test]
fn revision_45_binary_format_validation() {
    assert_eq!(
        unpair(eval("std/cbor", "EncodeBytes", vec![bytes(&[0, 255])])),
        bytes(&[0x42, 0, 255])
    );
    assert_std_error(eval("std/cbor", "DecodeBytes", vec![bytes(&[0x42, 0])]));
    assert_std_error(eval(
        "std/msgpack",
        "DecodeBytes",
        vec![bytes(&[0xc4, 1, 0, 0])],
    ));
    assert_eq!(
        unpair(eval(
            "std/msgpack",
            "EncodeTimestamp",
            vec![Value::Int(1), Value::Int(0)]
        )),
        bytes(&[0xd6, 0xff, 0, 0, 0, 1])
    );
    assert_std_error(eval(
        "std/msgpack",
        "EncodeTimestamp",
        vec![Value::Int(0), Value::Int(1_000_000_000)],
    ));
}

#[test]
fn revision_45_shared_native_vm_profile() {
    let b = build(
        include_str!("fixtures/stdlib-extended.nxsh"),
        false,
        &[],
        &contracts::Registry::default(),
    );
    let memory = nexa::vm::MemoryLimits {
        task: 24 * 1024 * 1024,
        ..Default::default()
    };
    let mut vm = Vm::new(
        Program::link(&b, &[]).unwrap(),
        Limits {
            fuel: 10_000_000,
            memory,
        },
    )
    .unwrap();
    for name in [
        "StdBinary45",
        "StdData45",
        "StdIni45",
        "StdCompression45",
        "StdArchive45",
        "StdSearch45",
        "StdUnicode45",
        "StdTime45",
        "StdCbor46",
        "StdMsgpack46",
    ] {
        assert_eq!(
            vm.invoke(name, &[]).unwrap(),
            Some(Value::Bool(true)),
            "{name}"
        );
    }
}

#[test]
fn revision_46_typed_nested_formats() {
    let c = "std/cbor";
    let m = "std/msgpack";
    let cbor =
        r#"["map",[[["int","1"],["tag","100",["array",[["bytes","AP8="],["simple",23]]]]]]]"#;
    let cwire = from_hex("a101d864824200fff7");
    let msgpack = r#"["array",[["bytes","AP8="],["ext",3,"AQI="],["timestamp","1",0]]]"#;
    let mwire = from_hex("93c40200ffd5030102d6ff00000001");
    for (pkg, tree, wire) in [(c, cbor, cwire), (m, msgpack, mwire)] {
        assert_eq!(unpair(eval(pkg, "EncodeTyped", vec![txt(tree)])), wire);
        assert_eq!(
            unpair(eval(pkg, "DecodeTyped", vec![wire.clone()])),
            txt(tree)
        );
        assert_std_error(eval(pkg, "Decode", vec![wire]));
    }
    let indefinite = from_hex("9f5f410041ffff7f61616162ffff");
    assert_eq!(
        unpair(eval(c, "DecodeTyped", vec![indefinite])),
        txt(r#"["array",[["bytes","AP8="],["text","ab"]]]"#)
    );
    for (pkg, raw, expected) in [
        (
            c,
            "3bffffffffffffffff",
            r#"["int","-18446744073709551616"]"#,
        ),
        (c, "1bffffffffffffffff", r#"["int","18446744073709551615"]"#),
        (m, "cfffffffffffffffff", r#"["int","18446744073709551615"]"#),
        (c, "f97e01", r#"["float16","32257"]"#),
        (m, "ca80000000", r#"["float32","2147483648"]"#),
    ] {
        let wire = from_hex(raw);
        assert_eq!(
            unpair(eval(pkg, "DecodeTyped", vec![wire.clone()])),
            txt(expected)
        );
        assert_eq!(unpair(eval(pkg, "EncodeTyped", vec![txt(expected)])), wire);
    }
}

#[test]
fn revision_46_typed_format_rejects_malformed_input() {
    for (pkg, raw) in [
        ("std/cbor", "9f01"),
        ("std/cbor", "bf01ff"),
        ("std/cbor", "5f5fffff"),
        ("std/cbor", "7f61c361a9ff"),
        ("std/cbor", "a20100180100"),
        ("std/cbor", "a2f93c0000fa3f80000000"),
        ("std/cbor", "a2a20102030400a20304010200"),
        ("std/cbor", "f818"),
        ("std/cbor", "c0"),
        ("std/cbor", "0000"),
        ("std/msgpack", "c1"),
        ("std/msgpack", "d4ff00"),
        ("std/msgpack", "d7ffffffffffffffffff"),
        ("std/msgpack", "820100cc0100"),
        ("std/msgpack", "c6ffffffff"),
        ("std/msgpack", "c000"),
    ] {
        assert_std_error(eval(pkg, "DecodeTyped", vec![from_hex(raw)]));
    }
    for (pkg, tree) in [
        ("std/cbor", r#"["tag","-1",["null"]]"#),
        ("std/cbor", r#"["simple",20]"#),
        ("std/cbor", r#"["int","18446744073709551616"]"#),
        (
            "std/cbor",
            r#"["map",[[["int","1"],["null"]],[["int","1"],["bool",true]]]]"#,
        ),
        ("std/msgpack", r#"["float16","0"]"#),
        ("std/msgpack", r#"["ext",-1,"AA=="]"#),
        ("std/msgpack", r#"["timestamp","1",1000000000]"#),
        ("std/msgpack", r#"["bytes","AB=="]"#),
        ("std/msgpack", r#"["null",0]"#),
    ] {
        assert_std_error(eval(pkg, "EncodeTyped", vec![txt(tree)]));
    }
    let mut nested = vec![0x81; 9];
    nested.push(0xf6);
    let decoded = unpair(eval("std/cbor", "DecodeTyped", vec![bytes(&nested)]));
    assert_eq!(
        unpair(eval("std/cbor", "EncodeTyped", vec![decoded])),
        bytes(&nested)
    );
    let (id, _) = stdlib::named("std/cbor", "DecodeTyped").unwrap();
    let mut stack = vec![bytes(&[0x01])];
    stdlib::execute(id, &mut stack).unwrap();
    assert_eq!(unpair(stack.pop().unwrap()), txt(r#"["int","1"]"#));
}

/// One more than a 16-bit field can count.
const LARGE: usize = 65_536;

#[test]
fn compression_admits_full_byte_slice_and_keeps_output_bound() {
    let raw = bytes(&vec![0x42; LARGE]);
    for (enc, dec) in [
        ("DeflateCompress", "DeflateDecompress"),
        ("GzipCompress", "GzipDecompress"),
        ("ZstdCompress", "ZstdDecompress"),
    ] {
        let packed = unpair(crypto_eval("std/compression", enc, vec![raw.clone()]));
        let result = crypto_eval(
            "std/compression",
            dec,
            vec![packed.clone(), Value::Int(LARGE as i64)],
        );
        assert_eq!(unpair(result), raw);
        for limit in [LARGE as i64 - 1, -1] {
            assert_std_error(crypto_eval(
                "std/compression",
                dec,
                vec![packed.clone(), Value::Int(limit)],
            ));
        }
        let (id, _) = stdlib::named("std/compression", dec).unwrap();
        let mut stack = vec![packed, Value::Int(LARGE as i64)];
        stdlib::execute(id, &mut stack).unwrap();
        assert_eq!(unpair(stack.pop().unwrap()), raw);
    }
}

#[test]
fn compression_without_scratch_reservation() {
    let b = build(
        include_str!("fixtures/stdlib-extended.nxsh"),
        false,
        &[],
        &contracts::Registry::default(),
    );
    let mut limits = Limits {
        fuel: 1000,
        ..Limits::default()
    };
    limits.memory.task = 64 * 1024;
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert_eq!(
        vm.invoke("StdCompressionBudget47", &[]).unwrap(),
        Some(Value::Bool(true))
    );
}

#[test]
fn base58_format_boundaries_without_native_fuel() {
    let path = "std/encoding";
    let raw = bytes(&vec![0xff; 512]);
    for (enc, dec) in [
        ("Base58Encode", "Base58Decode"),
        ("Base58CheckEncode", "Base58CheckDecode"),
    ] {
        let encoded = unpair(crypto_eval(path, enc, vec![raw.clone()]));
        assert_eq!(unpair(crypto_eval(path, dec, vec![encoded.clone()])), raw);
        for (name, value) in [(enc, raw.clone()), (dec, encoded)] {
            let (id, _) = stdlib::named(path, name).unwrap();
            let mut args = vec![value];
            let expected = eval(path, name, args.clone());
            stdlib::execute(id, &mut args).unwrap();
            assert_eq!(args, vec![expected]);
        }
    }
    let zeros = bytes(&vec![0; limits::BASE58_BYTES_GUARD]);
    let ones = txt(&"1".repeat(limits::BASE58_BYTES_GUARD));
    assert_eq!(
        unpair(crypto_eval(path, "Base58Encode", vec![zeros.clone()])),
        ones
    );
    assert_eq!(unpair(crypto_eval(path, "Base58Decode", vec![ones])), zeros);
    assert_std_error(crypto_eval(path, "Base58CheckEncode", vec![zeros]));
    let above = bytes(&vec![0; limits::BASE58_BYTES_GUARD + 1]);
    assert_std_error(crypto_eval(path, "Base58Encode", vec![above]));
}

#[test]
fn base58_without_native_costs() {
    let b = build(
        include_str!("fixtures/stdlib-extended.nxsh"),
        false,
        &[],
        &contracts::Registry::default(),
    );
    let mut limits = Limits {
        fuel: 1000,
        ..Limits::default()
    };
    limits.memory.task = 1024 * 1024;
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert_eq!(
        vm.invoke("StdBase58Budget50", &[]).unwrap(),
        Some(Value::Bool(true))
    );
}

#[test]
fn binary_document_codecs_use_format_and_resource_capacity() {
    let large_text = txt(&format!("\"{}\"", "x".repeat(9000)));
    let many_nodes = txt(&format!("[{}]", vec!["0"; 1100].join(",")));
    let typed = txt(&format!("[\"text\",\"{}\"]", "x".repeat(17000)));
    let raw = bytes(&vec![7; 9000]);
    for pkg in ["std/cbor", "std/msgpack"] {
        for value in [large_text.clone(), many_nodes.clone()] {
            let wire = unpair(crypto_eval(pkg, "Encode", vec![value.clone()]));
            assert_eq!(unpair(crypto_eval(pkg, "Decode", vec![wire])), value);
        }
        let wire = unpair(crypto_eval(pkg, "EncodeTyped", vec![typed.clone()]));
        assert_eq!(unpair(crypto_eval(pkg, "DecodeTyped", vec![wire])), typed);
        let wire = unpair(crypto_eval(pkg, "EncodeBytes", vec![raw.clone()]));
        assert_eq!(unpair(crypto_eval(pkg, "DecodeBytes", vec![wire])), raw);
        let raw = bytes(&vec![7; LARGE]);
        let wire = unpair(crypto_eval(pkg, "EncodeBytes", vec![raw.clone()]));
        assert_eq!(unpair(crypto_eval(pkg, "DecodeBytes", vec![wire])), raw);
    }
}

#[test]
fn text_document_codecs_use_format_and_resource_capacity() {
    let yaml = format!("a: [0{}]", ",0".repeat(1099));
    let toml = format!("a = [0{}]", ",0".repeat(1099));
    for (pkg, source) in [("std/yaml", yaml), ("std/toml", toml)] {
        let value = unpair(crypto_eval(pkg, "Parse", vec![txt(&source)]));
        let encoded = unpair(crypto_eval(pkg, "Encode", vec![value.clone()]));
        assert_eq!(unpair(crypto_eval(pkg, "Parse", vec![encoded])), value);
        let source = if pkg == "std/yaml" {
            format!("a: {}", "x".repeat(9000))
        } else {
            format!("a = \"{}\"", "x".repeat(9000))
        };
        let value = unpair(crypto_eval(pkg, "Parse", vec![txt(&source)]));
        assert_eq!(value, txt(&format!("{{\"a\":\"{}\"}}", "x".repeat(9000))));
    }
    let docs = "---\n0\n".repeat(40);
    assert_eq!(
        unpair(crypto_eval("std/yaml", "ParseAll", vec![txt(&docs)])),
        txt(&format!("[{}]", vec!["0"; 40].join(",")))
    );
    let xml = format!("<a>{}</a>", "<b/>".repeat(300));
    let value = unpair(crypto_eval("std/xml", "Parse", vec![txt(&xml)]));
    let encoded = unpair(crypto_eval("std/xml", "Encode", vec![value.clone()]));
    assert_eq!(
        unpair(crypto_eval("std/xml", "Parse", vec![encoded])),
        value
    );
    let text = "x".repeat(9000);
    let xml = format!("<a>{text}</a>");
    let value = unpair(crypto_eval("std/xml", "Parse", vec![txt(&xml)]));
    assert_eq!(
        unpair(crypto_eval("std/xml", "Encode", vec![value])),
        txt(&xml)
    );
}

#[test]
fn document_capacity_without_native_costs() {
    let b = build("@use cbor \"std/cbor\"\nexport fn Evaluate(string input) bool {\n\tbyte[] value, error e = cbor::Encode(input);\n\treturn e == nil;\n}\n", false, &[], &contracts::Registry::default());
    let input = txt(&format!("\"{}\"", "x".repeat(9000)));
    let mut limits = Limits {
        fuel: 100,
        ..Limits::default()
    };
    limits.memory.task = 2 * 1024 * 1024;
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert_eq!(
        vm.invoke("Evaluate", &[input]).unwrap(),
        Some(Value::Bool(true))
    );
}

#[test]
fn unicode_operations_above_old_caps_without_native_fuel() {
    let input = "a".repeat(9000);
    for (operation, expected) in [("NFC", txt(&input)), ("GraphemeCount", Value::Int(9000))] {
        let (id, _) = stdlib::named("std/unicode", operation).unwrap();
        let mut stack = vec![txt(&input)];
        stdlib::execute(id, &mut stack).unwrap();
        assert_eq!(stack, vec![pair(expected, None)]);
    }
}
