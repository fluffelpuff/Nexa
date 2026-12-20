//! Precompiled generic specializations and library export regression.

use nexa::{
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

/// Checks that two explicitly specialized numeric exports compile and that an imported integer
/// specialization executes, while an unexported byte specialization is rejected.
#[test]
fn precompiled_generic_exports() {
    let r = contracts::parse("component - testRoot").unwrap();
    let lib = compiler::compile_named(&["export fn Add[T numeric](T a, T b) T {\n\treturn a + b;\n}\nexport specialize Add[int];\nexport specialize Add[float64];\n"], true, Some("demo/math"), &[], &r).unwrap();
    assert_eq!(lib.functions.iter().filter(|f| f.exported).count(), 2);
    let libs = vec![("demo/math".into(), binary::encode(&lib).unwrap())];
    let app = compiler::compile_with_registry(&["@use demo::math\nexport fn Evaluate() int {\n\treturn math::Add[int](20, 22);\n}\ncomponent Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n"], false, &libs, &r).unwrap();
    let b = binary::encode(&app).unwrap();
    let mut v = Vm::new(
        linker::Program::link_with_registry(&b, &libs, &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    assert!(compiler::compile_with_registry(&["@use demo::math\nexport fn Evaluate() byte {\n\treturn math::Add[byte](byte(20), byte(22));\n}\ncomponent Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n"], false, &libs, &r).is_err());
}

/// Explicit exports and the specialization worklist accept more than 128 concrete types.
#[test]
fn more_than_128_specializations() {
    let mut source = String::from("export fn Identity[T](T x) T {\n\treturn x;\n}\n");
    for i in 1..=129 {
        source.push_str(&format!("export specialize Identity[int[{i}]];\n"));
    }
    let m = compiler::compile_named(
        &[&source],
        true,
        Some("demo/generic"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    assert_eq!(m.functions.iter().filter(|f| f.exported).count(), 129);
    let bytes = binary::encode(&m).unwrap();
    let mut expected = m;
    expected.language = Language::PlusPlus;
    assert_eq!(binary::decode(&bytes).unwrap(), expected);
}

/// More than eight generic parameters and specialization arguments use u16 metadata counts.
#[test]
fn generic_parameter_arity_is_not_eight() {
    let params = (0..9)
        .map(|i| format!("T{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let arguments = ["int"; 9].join(", ");
    let source = format!("export fn Identity[{params}](T0 x) T0 {{\n\treturn x;\n}}\nexport specialize Identity[{arguments}];\n");
    let module = compiler::compile_named(
        &[&source],
        true,
        Some("demo/arity"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    assert_eq!(module.functions.iter().filter(|f| f.exported).count(), 1);
    let bytes = binary::encode(&module).unwrap();
    let mut expected = module;
    expected.language = Language::PlusPlus;
    assert_eq!(binary::decode(&bytes).unwrap(), expected);
}

/// A generic struct exported by a library accepts both braced literal forms through its
/// alias.
#[test]
fn library_generic_struct_accepts_braced_literals() {
    let r = contracts::parse("component - testRoot").unwrap();
    let lib = compiler::compile_named(
        &["export struct Box[T any] {\n\tT value;\n}\n"],
        true,
        Some("demo/box"),
        &[],
        &r,
    )
    .unwrap();
    let libs = vec![("demo/box".into(), binary::encode(&lib).unwrap())];
    let app = compiler::compile_with_registry(&["@use demo::box\n\nexport fn Evaluate() int {\n\tbox::Box[int] a = box::Box[int]{value: 20};\n\tint n = 2;\n\tbox::Box[int] b = box::Box[int]{n};\n\tbox::Box[int] c = box::Box[int]{20,};\n\treturn a.value + b.value + c.value;\n}\n\ncomponent Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n"], false, &libs, &r).unwrap();
    let b = binary::encode(&app).unwrap();
    let mut v = Vm::new(
        linker::Program::link_with_registry(&b, &libs, &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}
