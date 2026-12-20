//! Typed JSON standard-library signatures, execution and verification.

use nexa::{
    vm::{Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};
use std::{collections::BTreeSet, sync::Arc};

/// Constructs a Nexa string from `s` (`&str`), returning a validated `Value`.
fn text(s: &str) -> Value {
    Value::text(s).unwrap()
}

/// Wraps element type `ty` (`Type`) in a slice type and returns the resulting `Type`.
fn slice(ty: Type) -> Type {
    Type::Slice(Arc::new(ty))
}

/// Wraps `ty` (`Type`) in an optional type and returns the resulting `Type`.
fn optional(ty: Type) -> Type {
    Type::Optional(Arc::new(ty))
}

/// Constructs a string-keyed map type with value type `ty` (`Type`) and returns a `Type`.
fn map(ty: Type) -> Type {
    Type::Map(Arc::new(Type::String), Arc::new(ty))
}

/// Resolves `name` (`&str`) in the typed JSON catalog, returning its reserved `Id`.
fn id(name: &str) -> Id {
    stdlib::typed_named("std/json", name).unwrap()
}

/// Executes the typed JSON operation `name` (`&str`) for `ty` (`&Type`) with input `arg`
/// (`Value`) without a native fuel charge. Returns `(Value, Value)` containing the result and error
/// fields; checks that the operand stack is exhausted.
fn run(name: &str, ty: &Type, arg: Value) -> (Value, Value) {
    let mut stack = vec![arg];
    stdlib::execute_typed(id(name), ty, &mut stack).unwrap();
    let Value::Tuple(_, values) = stack.pop().unwrap() else {
        panic!("expected result tuple");
    };
    assert!(stack.is_empty());
    (values[0].clone(), values[1].clone())
}

/// Decodes `json` (`&str`) as `ty` (`&Type`), asserting success and returning the decoded
/// `Value`.
fn decode(ty: &Type, json: &str) -> Value {
    let (value, err) = run("Decode", ty, text(json));
    assert_eq!(err, Value::Error(None), "decoding {json}");
    value
}

/// Asserts that decoding `json` (`&str`) as `ty` (`&Type`) yields the zero value and a nonempty
/// error. Returns `()`.
fn invalid(ty: &Type, json: &str) {
    let (value, err) = run("Decode", ty, text(json));
    assert_eq!(value, Value::zero(ty.clone()));
    assert!(matches!(err, Value::Error(Some(_))), "accepted {json}");
}

/// Checks disjoint catalog IDs, reserved host IDs and valid typed signatures while rejecting
/// unsupported types.
#[test]
fn typed_catalog_is_reserved_and_independent() {
    let mut ids: BTreeSet<_> = stdlib::catalog().map(|(_, _, id, _)| id).collect();
    for (path, name, id, _) in stdlib::typed_catalog() {
        assert!(ids.insert(id));
        assert!(stdlib::reserved_id(id));
        assert_eq!(stdlib::typed_named(path, name), Some(id));
        assert!(stdlib::lookup(id).is_none());
        assert!(contracts::parse(&format!("function {id} demo Fake int int")).is_err());
        assert!(stdlib::typed_signature(id, &Type::Int).is_ok());
    }
    assert_eq!(ids.len(), 565);
    assert!(stdlib::typed_signature(Id::new(1).unwrap(), &Type::Int).is_err());
    assert!(stdlib::typed_signature(id("Encode"), &Type::Error).is_err());
    assert!(stdlib::typed_signature(id("Decode"), &optional(optional(Type::Int))).is_err());
    let bad_map = Type::Map(Arc::new(Type::Int), Arc::new(Type::String));
    assert!(stdlib::typed_signature(id("Decode"), &bad_map).is_err());
    let iface = Type::Struct(
        "Interface".into(),
        vec![("_nexa_iface_tag".into(), Type::Int)].into(),
    );
    assert!(stdlib::typed_signature(id("Encode"), &iface).is_err());
}

/// Checks strict numeric grammar, scalar bounds, Unicode escape decoding and optional null
/// values, including malformed inputs.
#[test]
fn strict_numbers_strings_and_null() {
    assert_eq!(
        decode(&Type::Int, "-9223372036854775808"),
        Value::Int(i64::MIN)
    );
    assert_eq!(decode(&Type::Byte, "255"), Value::Byte(255));
    assert_eq!(
        decode(&Type::Float64, "-4.25e1"),
        Value::float(-42.5).unwrap()
    );
    assert_eq!(decode(&Type::Bool, " true "), Value::Bool(true));
    assert_eq!(decode(&Type::String, r#""\uD83E\uDD80\n""#), text("🦀\n"));
    assert_eq!(
        decode(&optional(Type::Int), "null"),
        Value::zero(optional(Type::Int))
    );
    assert_eq!(
        decode(&optional(Type::Int), "42"),
        Value::make(optional(Type::Int), vec![Value::Int(42)]).unwrap()
    );
    for source in [
        "9223372036854775808",
        "1.0",
        "1e1",
        "01",
        "null",
        "true",
        "1 2",
        "+1",
        "\"42\"",
    ] {
        invalid(&Type::Int, source);
    }
    for source in ["256", "-1", "1.1"] {
        invalid(&Type::Byte, source);
    }
    for source in ["1e9999", "NaN", "Infinity", "01", "1e", "1."] {
        invalid(&Type::Float64, source);
    }
    for source in [r#""\uD800""#, r#""\uDC00""#, r#""\q""#, "\"hello\" false"] {
        invalid(&Type::String, source);
    }
    invalid(&Type::Bool, "false true");
}

/// Checks deterministic nested JSON serialization and rejects missing, duplicate, extra or
/// incorrectly typed fields.
#[test]
fn nested_struct_collections_roundtrip_and_schema_errors() {
    let ty = Type::Struct(
        "Profile".into(),
        vec![
            ("name".into(), Type::String),
            ("scores".into(), map(slice(Type::Int))),
            ("point".into(), Type::Array(2, Arc::new(Type::Byte))),
            ("note".into(), optional(Type::String)),
        ]
        .into(),
    );
    let source = r#"{"note":null,"point":[0,255],"scores":{"b":[20,22],"a":[]},"name":"Ada"}"#;
    let value = decode(&ty, source);
    let (raw, err) = run("Encode", &ty, value.clone());
    assert_eq!(err, Value::Error(None));
    assert_eq!(
        raw,
        text(r#"{"name":"Ada","scores":{"a":[],"b":[20,22]},"point":[0,255],"note":null}"#)
    );
    let Value::String(raw) = raw else { panic!() };
    assert_eq!(decode(&ty, &raw), value);
    for source in [
        r#"{"name":"Ada","scores":{},"point":[0,1]}"#,
        r#"{"name":"Ada","name":"Bob","scores":{},"point":[0,1],"note":null}"#,
        r#"{"name":"Ada","scores":{},"point":[0,1],"note":null,"extra":false}"#,
        r#"{"name":"Ada","scores":{"x":[1],"\u0078":[2]},"point":[0,1],"note":null}"#,
        r#"{"name":"Ada","scores":{},"point":[0],"note":null}"#,
        r#"{"name":"Ada","scores":{"a":["1"]},"point":[0,1],"note":null}"#,
    ] {
        invalid(&ty, source);
    }
}

/// Checks collection limits and operation/type validation without consuming operands on
/// rejected calls.
#[test]
fn bounds_and_stack_are_enforced_before_execution() {
    assert!(Value::text(&format!(
        "[{}]",
        vec!["0"; data::MAX_COLLECTION + 1].join(",")
    ))
    .is_err());
    let mut stack = vec![text("42")];
    stdlib::execute_typed(id("Decode"), &Type::Int, &mut stack).unwrap();
    let Value::Tuple(_, values) = stack.pop().unwrap() else {
        panic!("expected result tuple")
    };
    assert_eq!(values[0], Value::Int(42));
    assert_eq!(values[1], Value::Error(None));

    stack.push(text("42"));
    // A rejected operation must not consume the caller's operands.
    let old = stack.clone();
    assert!(stdlib::execute_typed(id("Encode"), &Type::Int, &mut stack).is_err());
    assert!(stdlib::execute(id("Decode"), &mut stack).is_err());
    assert!(stdlib::execute_typed(Id::new(1).unwrap(), &Type::Int, &mut stack).is_err());
    assert_eq!(stack, old);
}

/// Checks typed JSON bytecode emission, binary round-tripping and execution of generic and
/// optional JSON operations in both language profiles.
#[test]
fn compile_and_execute_typed_json_with_generics() {
    let module =
        compiler::compile(&[include_str!("fixtures/json-typed.nxsh")], false, &[]).unwrap();
    assert!(module.hosts.is_empty());
    assert!(!module.imports.is_empty());
    assert!(module.dependencies.is_empty());
    let decoders: Vec<_> = module
        .imports
        .iter()
        .filter(|i| i.target == id("Decode"))
        .collect();
    assert!(
        decoders.len() > 1,
        "concrete JSON specializations must coexist"
    );
    for i in decoders {
        assert_eq!(i.alias, "std/json");
        assert_eq!(i.symbol, "Decode");
        assert!(module
            .functions
            .iter()
            .flat_map(|f| &f.code)
            .any(|op| matches!(op, Op::CallImport(local) if *local == i.id)));
    }
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(
        vm.invoke("Evaluate", &[]).unwrap(),
        Some(text("Typed JSON OK"))
    );
    assert_eq!(
        vm.invoke("JsonTypedGeneric", &[]).unwrap(),
        Some(Value::Int(42))
    );
    assert_eq!(
        vm.invoke("JsonTypedRoundtrip", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("JsonTypedInvalid", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("JsonTypedOptional", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    // Both language profiles may use the pure standard library; test the wire profile independently.
    let mut logic = module.clone();
    logic.language = Language::PlusPlus;
    logic.ui = None;
    let evaluate = logic
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    logic.functions.push(Function {
        id: Id::symbol("fn", "Main"),
        name: "Main".into(),
        exported: true,
        owner: None,
        asynchronous: false,
        signature: Signature {
            args: vec![],
            result: None,
        },
        locals: vec![],
        code: vec![Op::Call(evaluate), Op::Pop, Op::Return],
    });
    let mut vm = Vm::new(
        Program::link(&binary::encode(&logic).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
    assert_eq!(
        vm.invoke("Evaluate", &[]).unwrap(),
        Some(text("Typed JSON OK"))
    );
}

/// Rejects malformed typed JSON source calls and independently verifies that forged operation
/// IDs and types fail bytecode validation.
#[test]
fn compiler_and_verifier_reject_forged_typed_calls() {
    for source in [
        "@use json \"std/json\"\nexport fn Evaluate() {\n\tjson::Decode(\"1\");\n}\n",
        "@use json \"std/json\"\nexport fn Evaluate() {\n\tjson::Decode[error](\"null\");\n}\n",
        "@use json \"std/json\"\nexport fn Evaluate() {\n\tjson::Decode[int](1);\n}\n",
        "@use json \"std/json\"\nexport fn Evaluate() {\n\tjson::Encode[int](true);\n}\n",
        "@use json \"std/json\"\nexport fn Evaluate() {\n\tjson::Encode[int, byte](1);\n}\n",
        "export fn Evaluate() {\n\tjson.Decode[int](\"1\");\n}\n",
        "@use json \"std/json\"\nexport async fn Evaluate() {\n\tawait json::Decode[int](\"1\");\n}\n",
        "@use json \"std/json\"\nexport fn Evaluate() {\n\tdefer json::Encode(1);\n}\n",
    ] {
        assert!(compiler::compile(&[source], false, &[]).is_err(), "accepted {source}");
    }
    let module = compiler::compile(&["@use json \"std/json\"\nexport fn Evaluate() (int, error) {\n\treturn json::Decode[int](\"42\");\n}\n"], false, &[]).unwrap();
    // Bypass source checking to exercise the independent bytecode verifier.
    let entry = module
        .imports
        .iter()
        .find(|i| i.target == id("Decode"))
        .unwrap();
    for forged in [
        Op::CallImport(id("Decode")),
        Op::CallImport(Id::new(1).unwrap()),
    ] {
        let mut m = module.clone();
        let op = m
            .functions
            .iter_mut()
            .flat_map(|f| &mut f.code)
            .find(|o| matches!(o, Op::CallImport(..)))
            .unwrap();
        *op = forged;
        assert!(verifier::verify(&m).is_err());
    }
    for forged in [
        Import {
            target: Id::new(1).unwrap(),
            ..entry.clone()
        },
        Import {
            signature: stdlib::typed_signature(id("Decode"), &Type::Bool).unwrap(),
            ..entry.clone()
        },
        Import {
            signature: Signature {
                args: vec![Type::String],
                result: Some(Type::Tuple(vec![Type::Error, Type::Error].into())),
            },
            ..entry.clone()
        },
        Import {
            signature: Signature {
                args: vec![Type::String],
                result: Some(Type::Int),
            },
            ..entry.clone()
        },
    ] {
        let mut m = module.clone();
        *m.imports.iter_mut().find(|i| i.id == entry.id).unwrap() = forged;
        assert!(verifier::verify(&m).is_err());
    }
}

/// Checks that JSON conversion preserves the identity of a named struct exported by a linked
/// library.
#[test]
fn imported_struct_preserves_nominal_identity_in_json() {
    let lib = compiler::compile_named(
        &[r#"@use json "std/json"
export struct Person {
	string name;
	int age;
}
export fn Parse(string raw) (Person, error) {
	return json::Decode[Person](raw);
}
"#],
        true,
        Some("demo/people"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    let libs = vec![("demo/people".into(), binary::encode(&lib).unwrap())];
    let app = compiler::compile(
        &[r#"
@use people "demo/people"
@use json "std/json"
export fn Evaluate() bool {
	people::Person p, error err = people::Parse("{\"name\":\"Ada\",\"age\":42}");
	string raw, error e2 = json::Encode[people::Person](p);
	people::Person q, error e3 = json::Decode[people::Person](raw);
	return err == nil && e2 == nil && e3 == nil && q == p && q.age == 42;
}
"#],
        false,
        &libs,
    )
    .unwrap();
    let mut vm = Vm::new(
        Program::link(&binary::encode(&app).unwrap(), &libs).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Bool(true)));
}

/// Typed decoding uses the logical task cap without a separate scratch reservation.
#[test]
fn typed_json_without_scratch_budget() {
    let mut m = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 1;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let import = Import {
        id: Id::symbol("test", "json-decode"),
        target: id("Decode"),
        asynchronous: false,
        alias: "std/json".into(),
        symbol: "Decode".into(),
        symbol_version: None,
        signature: stdlib::typed_signature(id("Decode"), &slice(Type::Int)).unwrap(),
    };
    let local = import.id;
    m.imports.push(import);
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code = vec![
        Op::Const(text("[1,2,3,4,5,6,7,8]")),
        Op::CallImport(local),
        Op::Pop,
        Op::Const(Value::Int(1)),
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let limits = Limits {
        fuel: 5,
        memory: nexa::vm::MemoryLimits {
            task: 16 * 1024,
            ..Default::default()
        },
    };
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), limits).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(1)));
}
