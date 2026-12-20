//! Typed aggregate host responses and explicit library host capabilities.

use nexa::{
    vm::{Execution, Limits, Vm},
    *,
};
use nexa_compiler::compiler;
const CONTRACT: &str = "function - demo Echo struct(Payload,items:[]int,meta:map[string]int) struct(Payload,items:[]int,meta:map[string]int)\ncomponent - testRoot\n";
const APP: &str = r#"@use demo "demo"
struct Payload {
	int[] items;
	map[string, int] meta;
}
export async fn Evaluate() int {
	Payload data = Payload(int[]{20, 22}, map[string, int]{"a": 1});
	Payload result = await demo::Echo(data);
	return result.items[0] + result.items[1];
}
component Main() {
	viewnml {
		<testRoot/>
	}
}
"#;

/// Checks a suspended aggregate host call rejects a scalar response, accepts the original typed
/// payload, and returns the expected sum.
#[test]
fn host_aggregate_roundtrip() {
    let r = contracts::parse(CONTRACT).unwrap();
    let m = compiler::compile_with_registry(&[APP], false, &[], &r).unwrap();
    let b = binary::encode(&m).unwrap();
    let mut v = Vm::new(
        linker::Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let Execution::AwaitingHost(req) = v.start(Id::symbol("function", "Evaluate"), &[]).unwrap()
    else {
        panic!()
    };
    assert_eq!(v.pending_origin(req.sequence).unwrap(), None);
    assert!(v.resume(req.sequence, Some(Value::Int(42))).is_err());
    assert_eq!(
        v.resume(req.sequence, Some(req.args[0].clone())).unwrap(),
        Execution::Completed(Some(Value::Int(42)))
    );
}

/// Checks compilation and linking enforce library-specific host grants and that cancelling a
/// pending request removes its recorded library origin.
#[test]
fn library_host_requires_explicit_grant() {
    let plain = contracts::parse("function - demo Echo int int\ncomponent - testRoot").unwrap();
    let mut allowed = plain.clone();
    let id = nexa::contracts::function_id("demo", "Echo");
    allowed.grant_library_host("demo/lib", id).unwrap();
    let source = r#"@use demo "demo"
export async fn Echo(int n) int {
	return await demo::Echo(n);
}
"#;
    assert!(compiler::compile_named(&[source], true, Some("demo/lib"), &[], &plain).is_ok());
    let lib = compiler::compile_named(&[source], true, Some("demo/lib"), &[], &allowed).unwrap();
    let libs = vec![("demo/lib".into(), binary::encode(&lib).unwrap())];
    let app = compiler::compile_with_registry(
        &[r#"@use lib "demo/lib"
export async fn Evaluate() int {
	return await lib::Echo(42);
}
component Main() {
	viewnml {
		<testRoot/>
	}
}
"#],
        false,
        &libs,
        &allowed,
    )
    .unwrap();
    let b = binary::encode(&app).unwrap();
    assert!(linker::Program::link_with_registry(&b, &libs, &plain).is_err());
    let mut v = Vm::new(
        linker::Program::link_with_registry(&b, &libs, &allowed).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let Execution::AwaitingHost(req) = v.start(Id::symbol("function", "Evaluate"), &[]).unwrap()
    else {
        panic!()
    };
    assert_eq!(v.pending_origin(req.sequence).unwrap(), Some("demo/lib"));
    v.cancel_task(req.sequence).unwrap();
    assert!(v.pending_origin(req.sequence).is_err());
}
