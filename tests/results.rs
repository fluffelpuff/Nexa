//! Typed result tuples, deferred calls and asynchronous completion.

use nexa::{
    vm::{Execution, Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};
use std::sync::Arc;

/// Compiles `src` (`&str`) with `library` (`bool`), dependency bytes `libs` (`&[(String,
/// Vec<u8>)]`) and registry `r` (`&contracts::Registry`), returning encoded `Vec<u8>`.
fn build(src: &str, library: bool, libs: &[(String, Vec<u8>)], r: &contracts::Registry) -> Vec<u8> {
    binary::encode(
        &compiler::compile_named(&[src], library, library.then_some("math"), libs, r).unwrap(),
    )
    .unwrap()
}

/// Compiles and links host-free application `src` (`&str`) with default limits, returning a
/// fresh `Vm`.
fn local(src: &str) -> Vm {
    let b = build(src, false, &[], &contracts::Registry::default());
    Vm::new(Program::link(&b, &[]).unwrap(), Limits::default()).unwrap()
}

/// Constructs an `(int, error)` tuple `Value` from integer `n` (`i64`) and optional error text
/// `error` (`Option<&str>`).
fn pair(n: i64, error: Option<&str>) -> Value {
    Value::make(
        Type::Tuple(vec![Type::Int, Type::Error].into()),
        vec![Value::Int(n), Value::Error(error.map(Arc::from))],
    )
    .unwrap()
}

/// Checks typed success and error results, simultaneous assignment, reverse deferred-call
/// order, captured arguments and return evaluation before cleanup.
#[test]
fn typed_results_and_defer_order() {
    let mut vm = local(
        r#"state int log = 0;
fn record(int n) {
	log = log * 10 + n;
}
fn work(bool fail) (int, error) {
	int n = 1;
	defer record(n);
	n = 2;
	defer record(n);
	if fail {
		defer record(3);
		return 0, error("failed");
	}
	return 42, nil;
}
export fn Evaluate() (int, error) {
	return work(false);
}
export fn Failure() (int, error) {
	return work(true);
}
export fn Log() int {
	return log;
}
export fn Swap() int {
	int a, int b = 1, 2;
	a, b = b, a;
	return a * 10 + b;
}
export fn Message() string {
	int _, error err = work(true);
	return errorMessage(err);
}
export fn ReturnBeforeDefer() int {
	defer record(4);
	return log;
}
"#,
    );
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(pair(42, None)));
    assert_eq!(vm.invoke("Log", &[]).unwrap(), Some(Value::Int(21)));
    assert_eq!(
        vm.invoke("Failure", &[]).unwrap(),
        Some(pair(0, Some("failed")))
    );
    assert_eq!(vm.invoke("Log", &[]).unwrap(), Some(Value::Int(21321)));
    assert_eq!(vm.invoke("Swap", &[]).unwrap(), Some(Value::Int(21)));
    assert_eq!(
        vm.invoke("ReturnBeforeDefer", &[]).unwrap(),
        Some(Value::Int(21321))
    );
    assert_eq!(vm.invoke("Log", &[]).unwrap(), Some(Value::Int(213214)));
    assert_eq!(
        vm.invoke("Message", &[]).unwrap(),
        Some(Value::text("failed").unwrap())
    );
}

/// Checks deferred cleanup isolation between VMs, imported async metadata, successful and
/// failed results, and rejection of a mismatched library signature.
#[test]
fn library_results_defer_and_async_linking() {
    let r = contracts::parse(include_str!("fixtures/host.rows")).unwrap();
    let library = build(include_str!("fixtures/results-lib.nxsh"), true, &[], &r);
    let libs = vec![("math".into(), library)];
    let app = build(include_str!("fixtures/results.nxsh"), false, &libs, &r);
    let decoded = binary::decode(&app).unwrap();
    assert_eq!(binary::encode(&decoded).unwrap(), app);
    assert!(decoded
        .imports
        .iter()
        .any(|i| i.symbol == "Twice" && i.asynchronous));
    let mut a = Vm::new(
        Program::link_with_registry(&app, &libs, &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let mut b = Vm::new(
        Program::link_with_registry(&app, &libs, &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(a.invoke("Evaluate", &[]).unwrap(), Some(pair(21, None)));
    assert_eq!(
        a.invoke("LibraryCleanups", &[]).unwrap(),
        Some(Value::Int(3))
    );
    assert_eq!(
        b.invoke("LibraryCleanups", &[]).unwrap(),
        Some(Value::Int(0))
    );
    assert_eq!(
        a.invoke("LibraryAsync", &[Value::Int(21)]).unwrap(),
        Some(pair(42, None))
    );
    assert_eq!(
        a.invoke("LibraryAsync", &[Value::Int(1001)]).unwrap(),
        Some(pair(0, Some("number out of range")))
    );
    let wrong = vec![(
        "math".into(),
        build(
            &include_str!("fixtures/results-lib.nxsh")
                .replace("export async fn Twice", "export fn Twice"),
            true,
            &[],
            &r,
        ),
    )];
    assert!(Program::link_with_registry(&app, &wrong, &r).is_err());
    assert!(compiler::compile(&["@use math \"math\"\nexport fn Evaluate() (int, error) {\n\treturn math::Twice(21);\n}\n"], false, &libs).is_err());
}

/// Checks typed host responses, retry after a wrong response type, deferred cleanup after
/// successful completion and rollback on rejection.
#[test]
fn host_result_contract_and_defer_across_await() {
    let r = contracts::parse("function - demo TryDouble int (int,error)").unwrap();
    let src = r#"@use demo "demo"
state int cleaned = 0;
fn cleanup() {
	cleaned++;
}
export async fn Evaluate() (int, error) {
	defer cleanup();
	int value, error err = await demo::TryDouble(21);
	if err != nil {
		return 0, err;
	}
	return value, nil;
}
export fn Cleaned() int {
	return cleaned;
}
"#;
    let app = build(src, false, &[], &r);
    let mut vm = Vm::new(
        Program::link_with_registry(&app, &[], &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let id = Id::symbol("function", "Evaluate");
    let Execution::AwaitingHost(req) = vm.start(id, &[]).unwrap() else {
        panic!("expected host request")
    };
    assert_eq!(vm.invoke("Cleaned", &[]).unwrap(), Some(Value::Int(0)));
    // A type-invalid response must leave the pending request available for retry.
    assert!(vm.resume(req.sequence, Some(Value::Int(1))).is_err());
    assert_eq!(vm.pending_requests(), vec![req.sequence]);
    assert_eq!(
        vm.resume(req.sequence, Some(pair(0, Some("denied"))))
            .unwrap(),
        Execution::Completed(Some(pair(0, Some("denied"))))
    );
    assert_eq!(vm.invoke("Cleaned", &[]).unwrap(), Some(Value::Int(1)));
    let Execution::AwaitingHost(req) = vm.start(id, &[]).unwrap() else {
        panic!("expected host request")
    };
    vm.reject(req.sequence).unwrap();
    assert_eq!(vm.invoke("Cleaned", &[]).unwrap(), Some(Value::Int(1)));
    assert!(contracts::parse("function - demo Bad int (int,)").is_err());
}

/// Checks that arithmetic faults and exhausting the deferred-call memory budget leave previously
/// committed state unchanged.
#[test]
fn faults_rollback_and_defer_is_bounded() {
    let mut vm = local("state int n = 0;\nfn add() {\n\tn++;\n}\nexport fn Evaluate() int {\n\tdefer add();\n\tn = 1;\n\treturn 1 / 0;\n}\nexport fn Read() int {\n\treturn n;\n}\n");
    assert!(vm.invoke("Evaluate", &[]).is_err());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    let src = format!("state int n = 0;\nfn add() {{\n\tn++;\n}}\nexport fn Evaluate() {{\n{}}}\nexport fn Read() int {{\n\treturn n;\n}}\n", "\tdefer add();\n".repeat(33));
    let mut vm = local(&src);
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), None);
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(33)));
    let bytes = build(&src, false, &[], &contracts::Registry::default());
    let mut limits = Limits::default();
    limits.memory.task = 1024;
    let mut constrained = Vm::new(Program::link(&bytes, &[]).unwrap(), limits).unwrap();
    assert!(constrained
        .invoke("Evaluate", &[])
        .unwrap_err()
        .contains("budget"));
    assert_eq!(
        constrained.invoke("Read", &[]).unwrap(),
        Some(Value::Int(0))
    );
}

/// Rejects wrong result arity or type, invalid destructuring and asynchronous or
/// value-returning deferred targets, including forged bytecode.
#[test]
fn invalid_results_and_deferred_targets_rejected() {
    for src in [
        "export fn Evaluate() (int, error) {\n\treturn 1, false;\n}\n",
        "export fn Evaluate() (int, error) {\n\treturn 1;\n}\n",
        "export fn Evaluate() {\n\tint a, int b = 1;\n}\n",
        "export fn Evaluate() {\n\tint a, int b = 1, 2, 3;\n}\n",
        "export fn Evaluate() {\n\tint a, int a = 1, 2;\n}\n",
        "export fn Evaluate() {\n\tint _, int _ = 1, 2;\n}\n",
        "export fn Evaluate() {\n\tdefer bad();\n}\nfn bad() int {\n\treturn 1;\n}\n",
        "export fn Evaluate() {\n\tdefer bad();\n}\nasync fn bad() {}\n",
    ] {
        assert!(
            compiler::compile(&[src], false, &[]).is_err(),
            "accepted {src}"
        );
    }
    let mut m = compiler::compile(&["export fn Evaluate() {\n\tdefer good();\n}\nfn good() {}\nfn bad() int {\n\treturn 1;\n}\n"], false, &[]).unwrap();
    let bad = m.functions.iter().find(|f| f.name == "bad").unwrap().id;
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code[0] = Op::DeferCall(bad);
    assert!(verifier::verify(&m).is_err());
    assert!(Value::make(
        Type::Tuple(vec![Type::Int, Type::Error].into()),
        vec![Value::Int(0), Value::Bool(false)]
    )
    .is_err());
}
