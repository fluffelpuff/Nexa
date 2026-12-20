//! Nominal enum values use the existing typed bytecode and verification paths.
#![cfg(all(
    feature = "runtime",
    not(feature = "without-enum"),
    not(feature = "without-int"),
    not(feature = "without-byte")
))]
use nexa::{
    linker::Program,
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

fn compile(source: &str) -> Result<Module> {
    compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
}

const SOURCE: &str = "enum Status: byte {\n\tPending = 4,\n\tRunning,\n\tFinished = 8,\n}\nstate Status current = Status::Running;\nfn Main() {}\nexport fn Read() Status {\n\treturn current;\n}\nexport fn Initial() Status {\n\tStatus status;\n\treturn status;\n}\nexport fn FromInt(int n) Status {\n\treturn Status(n);\n}\nexport fn Matches(Status status) bool {\n\treturn status == Status::Running;\n}\nexport fn Number(Status status) int {\n\treturn int(status);\n}\n";

#[test]
fn enum_roundtrip_and_runtime() {
    let module = compile(SOURCE).unwrap();
    let ty = module
        .functions
        .iter()
        .find(|f| f.name == "Read")
        .unwrap()
        .signature
        .result
        .clone()
        .unwrap();
    let running = Value::enum_value(ty.clone(), 5).unwrap();
    let pending = Value::enum_value(ty.clone(), 4).unwrap();
    let encoded = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&encoded).unwrap(), module);
    let mut vm = Vm::new(Program::link(&encoded, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(running.clone()));
    assert_eq!(vm.invoke("Initial", &[]).unwrap(), Some(pending));
    assert_eq!(
        vm.invoke("FromInt", &[Value::Int(5)]).unwrap(),
        Some(running.clone())
    );
    assert_eq!(
        vm.invoke("Matches", &[running.clone()]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("Number", &[running]).unwrap(),
        Some(Value::Int(5))
    );
    assert!(vm.invoke("FromInt", &[Value::Int(6)]).is_err());
    assert!(vm.invoke("Matches", &[Value::Byte(5)]).is_err());
}

#[test]
fn enum_rejects_bad_declarations_and_operands() {
    for source in [
        "enum E {}\nfn Main() {}\n",
        "enum E: byte {\n\tA = 256,\n}\nfn Main() {}\n",
        "enum E: byte {\n\tA = 255,\n\tB,\n}\nfn Main() {}\n",
        "enum E {\n\tA,\n\tA,\n}\nfn Main() {}\n",
        "enum E {\n\tA = 1,\n\tB = 1,\n}\nfn Main() {}\n",
        "enum E {\n\tA,\n}\nfn Main() {\n\tE e = 0;\n}\n",
        "enum E {\n\tA,\n}\nfn Main() {\n\tE e = E::Missing;\n}\n",
        "enum E {\n\tA,\n}\nfn Main() {\n\tE e = E::A + E::A;\n}\n",
        "enum E {\n\tA,\n}\nenum F {\n\tA,\n}\nfn Main() {\n\tE e = F::A;\n}\n",
    ] {
        assert!(compile(source).is_err(), "accepted {source}");
    }
}

#[test]
fn enum_verifier_and_host_wire_reject_undeclared_members() {
    let mut module = compile(SOURCE).unwrap();
    let read = module
        .functions
        .iter_mut()
        .find(|f| f.name == "Read")
        .unwrap();
    let ty = read.signature.result.clone().unwrap();
    let v = Value::enum_value(ty.clone(), 5).unwrap();
    let mut bytes = vec![];
    binary::append_value(&mut bytes, &v);
    assert_eq!(binary::read_values(&bytes).unwrap(), vec![v]);
    *bytes.last_mut().unwrap() = 6;
    assert!(binary::read_values(&bytes).is_err());
    assert!(Value::enum_value(ty.clone(), 6).is_err());
    read.code = vec![Op::Const(Value::Enum(ty, 6)), Op::Return];
    assert!(verifier::verify(&module).is_err());
}

#[test]
fn enum_feature_restrictions_use_existing_profiles() {
    let registry = contracts::Registry::default();
    assert!(compiler::compile_with_feature_profile(
        &[SOURCE],
        false,
        None,
        &[],
        &registry,
        Language::PlusPlus,
        None,
        None,
        &[],
        &[],
        &["enum".into()]
    )
    .is_err());
    let source = format!(
        "{SOURCE}export fn Available() bool {{\n\treturn vm_feature_available(enum);\n}}\n"
    );
    let bytes = binary::encode(&compile(&source).unwrap()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    vm.disable_features(&["enum".into()]).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert!(vm.invoke("Read", &[]).is_err());
}

#[test]
fn enum_assembly_and_public_library_contract() {
    let registry = contracts::Registry::default();
    let source = "enum Status: byte { Pending = 4, Running }\nfn Main() -> void { Return; }\nexport fn Read() -> Status { Const enum Status Running; Return; }";
    let module = compiler::assembly::compile(&[source], false, None, &[], &registry, None).unwrap();
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert!(matches!(
        vm.invoke("Read", &[]).unwrap(),
        Some(Value::Enum(_, 5))
    ));
    let lib = compiler::compile_named_for_language(&["export enum Status {\n\tPending,\n\tRunning,\n}\nexport fn Match(Status status) bool {\n\treturn status == Status::Running;\n}\n"], true, Some("example/status"), &[], &registry, Language::PlusPlus).unwrap();
    let libs = vec![("example/status".into(), binary::encode(&lib).unwrap())];
    let app = "@use status \"example/status\"\nfn Main() {}\nexport fn Evaluate() bool {\n\treturn status::Match(status::Status::Running);\n}\n";
    let module = compiler::compile_named_for_language(
        &[app],
        false,
        None,
        &libs,
        &registry,
        Language::PlusPlus,
    )
    .unwrap();
    let mut vm = Vm::new(
        Program::link(&binary::encode(&module).unwrap(), &libs).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Bool(true)));
}
