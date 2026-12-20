//! Aggregate type validation, value semantics and transactional updates.

use nexa::{
    vm::{Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};
use std::sync::Arc;

/// Compiles application `source` (`&str`) using the test compiler. Returns `Module`; panics on
/// compilation failure.
fn build(source: &str) -> Module {
    compiler::compile(&[source], false, &[]).unwrap()
}

/// Compiles, encodes and links application `source` (`&str`) with default limits. Returns `Vm`;
/// panics on setup failure.
fn vm(source: &str) -> Vm {
    let bytes = binary::encode(&build(source)).unwrap();
    Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap()
}

/// Checks canonical bytecode round-tripping, nested aggregate updates, optional lookups and
/// inspected record values.
#[test]
fn all_aggregate_types_and_nested_updates_roundtrip() {
    let source = include_str!("fixtures/data.nxsh");
    let m = build(source);
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    assert_eq!(
        binary::encode(&binary::decode(&bytes).unwrap()).unwrap(),
        bytes
    );
    let mut v = vm(source);
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(34)));
    assert_eq!(
        v.invoke("Lookup", &[]).unwrap(),
        Some(Value::Optional(Type::Optional(Arc::new(Type::Int)), None))
    );
    assert_eq!(
        v.invoke("Selected", &[]).unwrap(),
        Some(Value::Optional(
            Type::Optional(Arc::new(Type::Int)),
            Some(Arc::new(Value::Int(2)))
        ))
    );
    let Some(Value::Sequence(_, items)) = v.invoke("Inspect", &[]).unwrap() else {
        panic!("expected people")
    };
    assert_eq!(items.len(), 2);
    let Value::Record(_, p) = &items[0] else {
        panic!("expected person")
    };
    assert_eq!(p.field(1).unwrap(), Value::Int(20));
}

/// Regular struct assignment keeps value semantics across the ABI-backed representation.
#[test]
fn regular_struct_copies_and_nested_field_updates() {
    let source = "struct Inner {\n\tstring text;\n\tint n;\n}\nstruct Outer {\n\tInner child;\n}\nexport fn Evaluate() int {\n\tOuter a = Outer(Inner(\"original\", 7));\n\tOuter b = a;\n\tb.child.n = 9;\n\treturn a.child.n * 10 + b.child.n;\n}\n";
    let mut vm = vm(source);
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(79)));
}

/// Checks copy semantics for slices, order-independent map equality, finite slicing and missing map
/// keys.
#[test]
fn value_semantics_map_equality_and_finite_slice() {
    let mut v = vm("export fn Evaluate() bool {\n\tint[] a = int[]{1, 2};\n\tint[] b = a;\n\tb[0] = 9;\n\tmap[string, int] m = map[string, int]{\"z\": 1, \"a\": 2};\n\tmap[string, int] n = map[string, int]{\"a\": 2, \"z\": 1};\n\treturn a[0] == 1 && b[0] == 9 && m == n && slice(a, 0, 1) == int[]{1} && !isSome(m[\"x\"]);\n}\n");
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Bool(true)));
}

/// Mutates a slice before an out-of-bounds access and requires the original aggregate value to
/// survive the fault.
#[test]
fn bounds_fault_rolls_back_complete_aggregate() {
    let mut v = vm("state int[] rows = int[]{1, 2};\nexport fn Evaluate() int {\n\trows[0] = 9;\n\treturn rows[2];\n}\nexport fn Read() int {\n\treturn rows[0];\n}\n");
    assert!(v.invoke("Evaluate", &[]).is_err());
    assert_eq!(v.invoke("Read", &[]).unwrap(), Some(Value::Int(1)));
}

/// Rejects recursive or duplicate fields, invalid array and map construction, incorrect aggregate
/// writes, invalid key types and excessive array sizes.
#[test]
fn malformed_types_and_operations_rejected() {
    for s in [
    "struct Bad {\n\tBad next;\n}\nexport fn Evaluate() {}\n",
    "struct P {\n\tint x;\n\tbool x;\n}\nexport fn Evaluate() {}\n",
    "state int[2] a = int[2]{1};\nexport fn Evaluate() {}\n",
    "state map[string, int] m = map[string, int]{\"x\": 1, \"x\": 2};\nexport fn Evaluate() {}\n",
    "export fn Evaluate() int {\n\tmap[string, int] m = map[string, int]{};\n\treturn m[\"x\"];\n}\n",
    "export fn Evaluate() {\n\tint[] a = int[]{1};\n\ta[0] = true;\n}\n",
    "export fn Evaluate() {\n\tint[1] a = int[1]{1};\n\ta = append(a, 2);\n}\n",
    "export fn Evaluate() {\n\t?int a = none(int);\n\ta = some(true);\n}\n",
    "export fn Evaluate() {\n\tmap[int[], int] a = map[int[], int]{};\n}\n",
    "export fn Evaluate() {\n\tint[65536] a = int[65536]{};\n}\n",
    ] {
        assert!(compiler::compile(&[s], false, &[]).is_err(), "accepted {s}");
    }
}

/// Checks that an imported public struct satisfies a library signature while a
/// local lookalike or incompatible field type cannot.
#[test]
fn typed_library_signatures_and_forward_types() {
    let lib = compiler::compile_named(&["export struct Pair {\n\tint a;\n\tint b;\n}\nexport fn Sum(Pair p) int {\n\treturn p.a + p.b;\n}\n"], true, Some("math"), &[], &contracts::Registry::default()).unwrap();
    let libs = vec![("math".into(), binary::encode(&lib).unwrap())];
    let app = compiler::compile(&["@use math \"math\"\nexport fn Evaluate() int {\n\treturn math::Sum(math::Pair(20, 22));\n}\n"], false, &libs).unwrap();
    let mut v = Vm::new(
        Program::link(&binary::encode(&app).unwrap(), &libs).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    assert!(compiler::compile(&["@use math \"math\"\nstruct Pair {\n\tint a;\n\tbool b;\n}\nexport fn Evaluate() int {\n\treturn math::Sum(Pair(20, true));\n}\n"], false, &libs).is_err());
    assert!(compiler::compile(&["@use math \"math\"\nstruct Pair {\n\tint a;\n\tint b;\n}\nexport fn Evaluate() int {\n\treturn math::Sum(Pair(20, 22));\n}\n"], false, &libs).is_err());
    assert!(compiler::compile(
        &[
            "export fn Evaluate() int {\n\tPair p = Pair(20, 22);\n\treturn p.a + p.b;\n}\n",
            "struct Pair {\n\tint a;\n\tint b;\n}\n"
        ],
        false,
        &[]
    )
    .is_ok());
}

/// Forges a slice construction with a Boolean element and requires the bytecode verifier to reject
/// the mismatched type.
#[test]
fn verifier_rejects_forged_aggregate_instructions() {
    let mut m = build("export fn Evaluate() int {\n\treturn 1;\n}\n");
    m.functions[0].code = vec![
        Op::Const(Value::Bool(true)),
        Op::Make(Type::Slice(Arc::new(Type::Int)), 1),
        Op::Len,
        Op::Return,
    ];
    assert!(verifier::verify(&m).is_err());
}

/// Type expressions deeper than the former descriptor limit retain their wire representation.
#[test]
fn nested_type_descriptor_has_no_eight_level_parser_cap() {
    let nested = format!("{}int", "?".repeat(20));
    let source = format!("export fn Accept({nested} value) {{}}");
    let module = build(&source);
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
}
