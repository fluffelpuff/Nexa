//! Info uses one typed instruction and the existing VM restrictions.
#![cfg(all(
    feature = "runtime",
    not(feature = "without-info"),
    not(feature = "without-int"),
    not(feature = "without-string"),
    not(feature = "without-bool")
))]
use nexa::{
    info::{InfoQuery, OPCODE},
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
fn vm(module: &Module) -> Vm {
    Vm::new(
        Program::link(&binary::encode(module).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap()
}
const SOURCE: &str = r#"@use std::info
fn Main() {}
export fn Version() string {
	return info::VMVersion();
}
export fn Root() bool {
	return info::IsRootStack();
}
export fn Stack() int {
	return info::StackId();
}
export fn Parent() int {
	return info::ParentStackId();
}
export fn Memory() int {
	return info::MemoryUsed();
}
export fn MemoryCap() int {
	return info::MemoryLimit();
}
export fn Fuel() int {
	return info::SharedFuelRemaining();
}
export fn Mode() string {
	return info::ExecutionMode();
}
export fn FsMode() string {
	return info::FileSystemMode();
}
export fn Available() bool {
	return vm_feature_available("std/info", "VMVersion");
}
export fn Capability(string name) bool {
	return info::FeatureAvailable(name);
}
export fn Opcode(int tag) bool {
	return info::OpcodeAvailable(tag);
}
export fn Restriction(int tag) string {
	return info::OpcodeRestriction(tag);
}
"#;

#[test]
fn info_intrinsic_roundtrip_and_root_runtime() {
    assert!(InfoQuery::from_id(2).is_err());
    assert!(InfoQuery::named("NXBCVersion").is_none());
    let module = compile(SOURCE).unwrap();
    let f = module
        .functions
        .iter()
        .find(|f| f.name == "Version")
        .unwrap();
    assert_eq!(f.code, vec![Op::Info(InfoQuery::VMVersion), Op::Return]);
    assert!(!module.imports.iter().any(|i| i.alias == "std/info"));
    assert_eq!(
        binary::decode(&binary::encode(&module).unwrap()).unwrap(),
        module
    );
    let mut vm = vm(&module);
    assert_eq!(
        vm.invoke("Version", &[]).unwrap(),
        Some(Value::text(env!("CARGO_PKG_VERSION")).unwrap())
    );
    assert_eq!(vm.invoke("Root", &[]).unwrap(), Some(Value::Bool(true)));
    assert_eq!(vm.invoke("Stack", &[]).unwrap(), Some(Value::Int(0)));
    assert_eq!(vm.invoke("Parent", &[]).unwrap(), Some(Value::Int(-1)));
    assert!(matches!(vm.invoke("Memory", &[]).unwrap(), Some(Value::Int(n)) if n > 0));
    assert_eq!(vm.invoke("MemoryCap", &[]).unwrap(), Some(Value::Int(-1)));
    assert_eq!(
        vm.invoke("Mode", &[]).unwrap(),
        Some(Value::text("interpreter").unwrap())
    );
    vm.set_shared_fuel_budget(Some(20));
    assert_eq!(vm.invoke("Fuel", &[]).unwrap(), Some(Value::Int(19)));
    assert_eq!(
        vm.invoke("Capability", &[Value::text("float32").unwrap()])
            .unwrap(),
        Some(Value::Bool(!cfg!(feature = "without-float32")))
    );
    assert_eq!(
        vm.invoke("Opcode", &[Value::Int(45)]).unwrap(),
        Some(Value::Bool(false))
    );
}

#[test]
fn info_query_profiles_and_opcode_restrictions() {
    let module = compile(SOURCE).unwrap();
    let mut vm = vm(&module);
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    vm.disable_features(&["info.vm.version".into()]).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert!(vm.invoke("Version", &[]).is_err());
    assert_eq!(vm.invoke("Stack", &[]).unwrap(), Some(Value::Int(0)));
    vm.restrict_opcode(None, RestrictionTarget::Opcode(5), RestrictionMode::Trap)
        .unwrap();
    assert_eq!(
        vm.invoke("Opcode", &[Value::Int(5)]).unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(
        vm.invoke("Restriction", &[Value::Int(5)]).unwrap(),
        Some(Value::text("trap").unwrap())
    );
    vm.restrict_opcode(
        None,
        RestrictionTarget::Opcode(OPCODE),
        RestrictionMode::Skip,
    )
    .unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert!(vm
        .invoke("Stack", &[])
        .unwrap_err()
        .contains("cannot be safely skipped"));
    let mut other = Vm::new(
        Program::link(&binary::encode(&module).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap();
    other.disable_features(&["info".into()]).unwrap();
    assert_eq!(
        other.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert!(other.invoke("Stack", &[]).is_err());
    let registry = contracts::Registry::default();
    for feature in ["info", "info.vm.version"] {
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
            &[feature.into()]
        )
        .is_err());
    }
}

#[test]
fn info_verifier_rejects_bad_types_and_accepts_all_query_signatures() {
    for source in [
        "@use std::info\nfn Main() {\n\tint n = info::VMVersion();\n}\n",
        "@use std::info\nfn Main() {\n\tbool b = info::OpcodeAvailable(\"Add\");\n}\n",
        "@use std::info\nfn Main() {\n\tint n = info::MemoryUsed(1);\n}\n",
        "@use std::info\nfn Main() {\n\tint n = info::Missing();\n}\n",
    ] {
        assert!(compile(source).is_err());
    }
    let mut module = compile(SOURCE).unwrap();
    let f = module
        .functions
        .iter_mut()
        .find(|f| f.name == "Stack")
        .unwrap();
    f.code = vec![Op::Info(InfoQuery::OpcodeAvailable), Op::Return];
    assert!(verifier::verify(&module).is_err());
    for &query in info::QUERIES {
        let mut module =
            compile("fn Main() {}\nexport fn Query() int {\n\treturn 0;\n}\n").unwrap();
        let f = module
            .functions
            .iter_mut()
            .find(|f| f.name == "Query")
            .unwrap();
        let signature = query.signature();
        f.signature.result = signature.result;
        f.code = signature
            .args
            .into_iter()
            .map(|ty| Op::Const(Value::zero(ty)))
            .collect();
        f.code.extend([Op::Info(query), Op::Return]);
        assert!(
            verifier::verify(&module).is_ok(),
            "invalid query signature: {query:?}"
        );
    }
}

#[cfg(not(feature = "without-assembly"))]
#[test]
fn info_assembly_is_verified() {
    let source =
        "fn Main() -> void { Return; }\nexport fn Read() -> int { Info STACK_ID; Return; }";
    let module = compiler::assembly::compile(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        None,
    )
    .unwrap();
    assert_eq!(
        vm(&module).invoke("Read", &[]).unwrap(),
        Some(Value::Int(0))
    );
    assert!(compiler::assembly::compile(
        &["fn Main() -> void { Info MISSING; Pop; Return; }"],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        None
    )
    .is_err());
}

#[test]
fn info_filesystem_mode_reflects_effective_profile() {
    let mut vm = vm(&compile(SOURCE).unwrap());
    let initial = if cfg!(feature = "without-fs") {
        "disabled"
    } else {
        "restricted"
    };
    assert_eq!(
        vm.invoke("FsMode", &[]).unwrap(),
        Some(Value::text(initial).unwrap())
    );
    vm.disable_features(&["fs".into()]).unwrap();
    assert_eq!(
        vm.invoke("FsMode", &[]).unwrap(),
        Some(Value::text("disabled").unwrap())
    );
}
