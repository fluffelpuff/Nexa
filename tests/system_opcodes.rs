//! System instruction wire, verifier, linker and runtime tests.
use nexa::{contracts::Registry, linker::Program, *};

fn symbol() -> NsiSymbol {
    NsiSymbol {
        manufacturer: Id::new(11).unwrap(),
        namespace: Id::new(12).unwrap(),
        name: "Test".into(),
        version: SymbolVersion::INITIAL,
    }
}
fn contract() -> NsiFunction {
    NsiFunction {
        symbol: symbol(),
        signature: Signature {
            args: vec![Type::Int],
            result: None,
        },
        asynchronous: false,
    }
}
fn app() -> Module {
    nexa_compiler::compiler::compile_named_for_language(
        &["fn Main() {}\nfn Handle(int value) {}\n"],
        false,
        None,
        &[],
        &Registry::default(),
        Language::PlusPlus,
    )
    .unwrap()
}
fn set_main(m: &mut Module, code: Vec<Op>) {
    m.functions
        .iter_mut()
        .find(|f| f.name == "Main")
        .unwrap()
        .code = code;
}

#[test]
fn nsi_calls_are_typed_and_need_an_explicit_grant() {
    let mut m = app();
    let contract = contract();
    set_main(
        &mut m,
        vec![
            Op::Const(Value::Int(1)),
            Op::CallNSI(contract.clone()),
            Op::Return,
        ],
    );
    let encoded = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&encoded).unwrap(), m);
    Program::check_links(&encoded, &[]).unwrap();
    let mut registry = Registry::default();
    let program = Program::link_with_registry(&encoded, &[], &registry).unwrap();
    assert!(program
        .resolve_nsi_function(0, &contract)
        .unwrap_err()
        .contains("unavailable"));
    registry.register_nsi_function(contract.clone()).unwrap();
    let program = Program::link_with_registry(&encoded, &[], &registry).unwrap();
    assert!(program
        .resolve_nsi_function(0, &contract)
        .unwrap_err()
        .contains("not granted"));
    registry
        .grant_nsi_function(ModuleIdentity::Library("test".into()), &contract)
        .unwrap();
    let program = Program::link_with_registry(&encoded, &[], &registry).unwrap();
    assert!(program
        .resolve_nsi_function(0, &contract)
        .unwrap_err()
        .contains("not granted"));
    registry
        .grant_nsi_function(ModuleIdentity::Application, &contract)
        .unwrap();
    let program = Program::link_with_registry(&encoded, &[], &registry).unwrap();
    assert_eq!(
        program.resolve_nsi_function(0, &contract).unwrap(),
        &contract
    );
    for code in [
        vec![
            Op::Const(Value::Bool(true)),
            Op::CallNSI(contract.clone()),
            Op::Return,
        ],
        vec![
            Op::Const(Value::Int(1)),
            Op::AwaitNSI(contract.clone()),
            Op::Return,
        ],
        vec![Op::CallNSI(contract.clone()), Op::Return],
        vec![
            Op::Const(Value::Int(1)),
            Op::AwaitNSI(NsiFunction {
                asynchronous: true,
                ..contract.clone()
            }),
            Op::Return,
        ],
    ] {
        set_main(&mut m, code);
        assert!(verifier::verify(&m).is_err());
    }
}

#[test]
fn event_subscriptions_have_distinct_opaque_types_and_grants() {
    let mut m = app();
    let handler = m.functions.iter().find(|f| f.name == "Handle").unwrap().id;
    let host = HostEvent {
        id: nexa::contracts::event_id("test", "Ready"),
        alias: "test".into(),
        name: "Ready".into(),
        args: vec![Type::Int],
    };
    let nsi = NsiEvent {
        symbol: symbol(),
        args: vec![Type::Int],
    };
    set_main(
        &mut m,
        vec![
            Op::SubscribeHost(host.clone(), handler),
            Op::UnsubscribeHost,
            Op::SubscribeNSI(nsi.clone(), handler),
            Op::UnsubscribeNSI,
            Op::Return,
        ],
    );
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    let mut registry = Registry::default();
    registry.register_host_event(host.clone()).unwrap();
    registry.register_nsi_event(nsi.clone()).unwrap();
    assert!(Program::link_with_registry(&bytes, &[], &registry).is_err());
    registry
        .grant_host_event(ModuleIdentity::Application, host.id)
        .unwrap();
    assert!(Program::link_with_registry(&bytes, &[], &registry).is_err());
    registry
        .grant_nsi_event(ModuleIdentity::Application, &nsi)
        .unwrap();
    Program::link_with_registry(&bytes, &[], &registry).unwrap();
    for code in [
        vec![
            Op::SubscribeHost(host.clone(), handler),
            Op::UnsubscribeNSI,
            Op::Return,
        ],
        vec![
            Op::SubscribeNSI(nsi.clone(), handler),
            Op::UnsubscribeHost,
            Op::Return,
        ],
        vec![Op::Const(Value::Int(1)), Op::UnsubscribeHost, Op::Return],
        vec![
            Op::SubscribeNSI(
                NsiEvent {
                    args: vec![Type::Bool],
                    ..nsi.clone()
                },
                handler,
            ),
            Op::UnsubscribeNSI,
            Op::Return,
        ],
        vec![
            Op::SubscribeHost(host.clone(), Id::new(999).unwrap()),
            Op::UnsubscribeHost,
            Op::Return,
        ],
    ] {
        set_main(&mut m, code);
        assert!(verifier::verify(&m).is_err());
    }
}

#[test]
fn feature_queries_and_restrictions_are_statically_checked() {
    let mut m = app();
    set_main(
        &mut m,
        vec![
            Op::Feature(features::QUERY, vec![0, 1]),
            Op::Pop,
            Op::RestrictOpcode(RestrictionTarget::Feature(0x100), RestrictionMode::Trap),
            Op::Return,
        ],
    );
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    for code in [
        vec![Op::Feature(0, vec![1]), Op::Pop, Op::Return],
        vec![Op::Feature(0x100, vec![]), Op::Return],
        vec![
            Op::RestrictOpcode(RestrictionTarget::Opcode(45), RestrictionMode::Trap),
            Op::Return,
        ],
        vec![Op::Feature(0, vec![0, 1]), Op::Return],
    ] {
        set_main(&mut m, code);
        assert!(verifier::verify(&m).is_err());
    }
}

#[test]
fn guarded_unknown_feature_has_a_verified_fallback() {
    use Op::*;
    let mut m = app();
    let query = Feature(features::QUERY, 256u16.to_le_bytes().to_vec());
    let optional = Feature(256, vec![1, 2]);
    set_main(
        &mut m,
        vec![query.clone(), JumpFalse(3), optional.clone(), Return],
    );
    let encoded = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&encoded).unwrap(), m);
    for code in [
        vec![
            Feature(0, 257u16.to_le_bytes().to_vec()),
            JumpFalse(3),
            optional.clone(),
            Return,
        ],
        vec![
            Const(Value::Bool(true)),
            JumpFalse(3),
            optional.clone(),
            Return,
        ],
        vec![
            Const(Value::Bool(true)),
            JumpFalse(4),
            query.clone(),
            JumpFalse(5),
            optional.clone(),
            Return,
        ],
        vec![
            Const(Value::Bool(true)),
            JumpFalse(3),
            query.clone(),
            JumpFalse(5),
            optional.clone(),
            Return,
        ],
        vec![optional.clone(), Return],
    ] {
        set_main(&mut m, code);
        assert!(verifier::verify(&m).is_err());
    }
}

#[test]
fn optional_feature_guards_cover_closed_true_arms() {
    use Op::*;
    let mut m = app();
    let q = Feature(features::QUERY, 256u16.to_le_bytes().to_vec());
    let q2 = Feature(features::QUERY, 257u16.to_le_bytes().to_vec());
    let f = Feature(256, vec![1, 2]);
    let f2 = Feature(257, vec![]);
    // Multiple operations, intervening ordinary code, and an internal branch.
    for code in [
        vec![
            q.clone(),
            JumpFalse(8),
            Const(Value::Int(7)),
            Pop,
            f.clone(),
            Const(Value::Bool(true)),
            JumpFalse(8),
            f.clone(),
            Return,
        ],
        vec![
            q.clone(),
            JumpFalse(7),
            q2.clone(),
            JumpFalse(6),
            f2.clone(),
            f.clone(),
            f.clone(),
            Return,
        ],
        vec![
            q.clone(),
            JumpFalse(8),
            LoopEnter,
            Const(Value::Bool(false)),
            JumpFalse(8),
            f.clone(),
            f.clone(),
            LoopBack(2),
            Return,
        ],
    ] {
        set_main(&mut m, code);
        let bytes = binary::encode(&m).unwrap();
        assert_eq!(binary::decode(&bytes).unwrap(), m);
    }
    for code in [
        // Bypass a query by entering its true arm after ordinary instructions.
        vec![
            Const(Value::Bool(true)),
            JumpFalse(6),
            q.clone(),
            JumpFalse(7),
            Const(Value::Int(1)),
            Pop,
            f.clone(),
            Return,
        ],
        // The guard ends at the false target; it cannot protect a later feature.
        vec![q.clone(), JumpFalse(3), f.clone(), f.clone(), Return],
        // Availability of a different ID proves nothing about this one.
        vec![q.clone(), JumpFalse(4), f2.clone(), f.clone(), Return],
        // Nested guard expires while the outer guard is still active.
        vec![
            q.clone(),
            JumpFalse(6),
            q2.clone(),
            JumpFalse(5),
            f2.clone(),
            f2.clone(),
            Return,
        ],
        // Both normal and optional paths must agree at the join.
        vec![
            q.clone(),
            JumpFalse(4),
            f.clone(),
            Const(Value::Int(1)),
            Pop,
            Return,
        ],
    ] {
        set_main(&mut m, code);
        assert!(verifier::verify(&m).is_err());
    }
}

#[test]
fn structured_skip_requires_a_real_join_and_matching_stack() {
    use Op::*;
    let mut m = app();
    set_main(
        &mut m,
        vec![
            Const(Value::Bool(true)),
            JumpFalseBlock(4, 5),
            Const(Value::Int(1)),
            Jump(5),
            Const(Value::Int(2)),
            Pop,
            Return,
        ],
    );
    // Normal branches merge with an integer; SKIP would merge with an empty stack.
    assert!(verifier::verify(&m).is_err());
    set_main(
        &mut m,
        vec![
            Const(Value::Bool(true)),
            JumpFalseBlock(3, 5),
            Jump(4),
            Const(Value::Int(2)),
            Pop,
            Return,
        ],
    );
    assert!(verifier::verify(&m).is_err());
    set_main(
        &mut m,
        vec![
            Const(Value::Bool(true)),
            JumpFalseBlock(4, 6),
            Const(Value::Int(1)),
            Jump(6),
            Const(Value::Int(2)),
            Pop,
            Return,
        ],
    );
    assert!(verifier::verify(&m).is_err());
    set_main(
        &mut m,
        vec![
            Const(Value::Bool(true)),
            JumpFalseBlock(4, 5),
            RestrictOpcode(RestrictionTarget::Opcode(79), RestrictionMode::Trap),
            Jump(5),
            RestrictOpcode(RestrictionTarget::Opcode(80), RestrictionMode::Trap),
            Return,
        ],
    );
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    assert_eq!(binary::opcode_tag(&JumpFalseBlock(4, 5)), 20);
    // A real terminal true arm may join through its ordinary false arm.
    set_main(
        &mut m,
        vec![
            Const(Value::Bool(true)),
            JumpFalseBlock(3, 5),
            Return,
            Const(Value::Int(1)),
            Pop,
            Return,
        ],
    );
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    // Neither ordinary branch reaches the alleged join; SKIP cannot invent it.
    set_main(
        &mut m,
        vec![
            Const(Value::Bool(true)),
            JumpFalseBlock(3, 4),
            Return,
            Return,
            Return,
        ],
    );
    assert!(verifier::verify(&m).is_err());
}

fn source_module(source: &str, registry: &Registry) -> Result<Module> {
    nexa_compiler::compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &[],
        registry,
        Language::PlusPlus,
    )
}

#[test]
fn source_nsi_contracts_are_independent_of_installed_libraries() {
    let source = r#"#registry
	0x0001:0x0002 Connect@1.10 (string) -> int = NSI_CONNECT
	0x0001:0x0002 async Receive@2.0 (int) -> string = NSI_RECEIVE
	0x0001:0x0002 event DataReceived@1.0 (int, string) = NSI_DATA
#end
fn Main() {
	int n = NSI_CONNECT("address");
	NsiSubscription subscription = subscribeNSI(NSI_DATA, Handle);
	unsubscribeNSI(subscription);
}
fn Handle(int n, string data) {}
async fn Read(int n) string {
	return await NSI_RECEIVE(n);
}
"#;
    let mut registry = Registry::default();
    let m = source_module(source, &registry).unwrap();
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    assert!(Program::link_with_registry(&bytes, &[], &registry).is_err());
    for op in m.functions.iter().flat_map(|f| &f.code) {
        match op {
            Op::CallNSI(contract) | Op::AwaitNSI(contract) => {
                if contract.symbol.name == "Connect" {
                    assert_eq!(contract.symbol.version.minor, 10);
                }
                registry.register_nsi_function(contract.clone()).unwrap();
                registry
                    .grant_nsi_function(ModuleIdentity::Application, contract)
                    .unwrap();
            }
            Op::SubscribeNSI(contract, _) => {
                registry.register_nsi_event(contract.clone()).unwrap();
                registry
                    .grant_nsi_event(ModuleIdentity::Application, contract)
                    .unwrap();
            }
            _ => {}
        }
    }
    Program::link_with_registry(&bytes, &[], &registry).unwrap();
    for bad in [
        source.replace("NSI_CONNECT(\"address\")", "NSI_CONNECT(true)"),
        source.replace("await NSI_RECEIVE(n)", "NSI_RECEIVE(n)"),
        source.replace(
            "subscribeNSI(NSI_DATA, Handle)",
            "subscribeNSI(NSI_DATA, Main)",
        ),
        source.replace("= NSI_RECEIVE", "= NSI_CONNECT"),
    ] {
        assert!(source_module(&bad, &Registry::default()).is_err());
    }
}

#[test]
fn source_host_event_import_and_subscription_are_typed() {
    let mut registry = Registry::default();
    let event = HostEvent {
        id: nexa::contracts::event_id("example/events", "Ready"),
        alias: "example/events".into(),
        name: "Ready".into(),
        args: vec![Type::Int],
    };
    registry.register_host_event(event.clone()).unwrap();
    let source = r#"@use events "example/events"
fn Main() {
	HostSubscription sub = subscribeHost(events::Ready, Handle);
	unsubscribeHost(sub);
}
fn Handle(int n) {}
"#;
    let m = source_module(source, &registry).unwrap();
    let bytes = binary::encode(&m).unwrap();
    assert!(Program::link_with_registry(&bytes, &[], &registry).is_err());
    registry
        .grant_host_event(ModuleIdentity::Application, event.id)
        .unwrap();
    Program::link_with_registry(&bytes, &[], &registry).unwrap();
    assert!(source_module(
        &source.replace("unsubscribeHost(sub)", "unsubscribeNSI(sub)"),
        &registry
    )
    .is_err());
}

#[cfg(feature = "runtime")]
#[test]
fn query_and_restriction_execute_with_verified_fallback_and_skip() {
    use nexa::vm::{Limits, Vm};
    let source = r#"fn Main() {}
export fn Fallback() int {
	int n = 0;
	if featureAvailable(256) {
		feature(256, "0102");
		n = 1;
	} else {
		n = 42;
	}
	return n;
}
export fn Query() bool {
	return featureAvailable(0);
}
export fn SetSkip() {
	restrictOpcode(20, SKIP);
}
export fn SetTrap() {
	restrictOpcode(20, TRAP);
}
export fn Conditional() int {
	int n = 42;
	if true {
		n = 1;
	} else {
		n = 2;
	}
	return n;
}
"#;
    let m = source_module(source, &Registry::default()).unwrap();
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Fallback", &[]).unwrap(), Some(Value::Int(42)));
    assert_eq!(vm.invoke("Query", &[]).unwrap(), Some(Value::Bool(true)));
    assert_eq!(vm.invoke("Conditional", &[]).unwrap(), Some(Value::Int(1)));
    vm.invoke("SetSkip", &[]).unwrap();
    assert_eq!(vm.invoke("Conditional", &[]).unwrap(), Some(Value::Int(42)));
    vm.invoke("SetTrap", &[]).unwrap();
    vm.invoke("SetSkip", &[]).unwrap();
    assert!(vm.invoke("Conditional", &[]).is_err());
}

#[test]
fn source_structured_conditionals_include_safe_loop_and_switch_bodies() {
    let source = r#"fn Main() {}
export fn Nested() int {
	int n = 0;
	for int _, int v = range int[]{1, 2} {
		if v == 1 {
			if v == 1 {
				n = n + v;
			}
		}
	}
	switch n {
		case 1:
		if n == 1 {
			n = 42;
		}
		default:
		n = 0;
	}
	return n;
}
export fn Escape() int {
	int n = 42;
	for int _, int v = range int[]{1} {
		if v == 1 {
			continue;
		} else {
			n = 0;
		}
	}
	return n;
}
export fn Terminal() int {
	if true {
		return 1;
	} else {
		return 2;
	}
}
"#;
    let m = source_module(source, &Registry::default()).unwrap();
    let code = |name| &m.functions.iter().find(|f| f.name == name).unwrap().code;
    assert_eq!(
        code("Nested")
            .iter()
            .filter(|op| matches!(op, Op::JumpFalseBlock(..)))
            .count(),
        3
    );
    assert!(!code("Escape")
        .iter()
        .any(|op| matches!(op, Op::JumpFalseBlock(..))));
    assert!(!code("Terminal")
        .iter()
        .any(|op| matches!(op, Op::JumpFalseBlock(..))));
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
}

#[cfg(feature = "runtime")]
#[test]
fn extended_feature_fallbacks_and_structured_skip_execute() {
    use nexa::vm::{Limits, Vm};
    let source = r#"fn Main() {}
export fn Fallback() int {
	int n = 0;
	if featureAvailable(256) {
		n = 1;
		feature(256, "0102");
		if featureAvailable(257) {
			feature(257, "03");
		}
		feature(256, "04");
	} else {
		n = 42;
	}
	return n;
}
export fn ThenReturn() int {
	int n = 42;
	restrictOpcode(20, SKIP);
	if true {
		return 1;
	} else {
		n = 2;
	}
	return n;
}
export fn ElseReturn() int {
	int n = 42;
	restrictOpcode(20, SKIP);
	if false {
		n = 2;
	} else {
		return 1;
	}
	return n;
}
export fn InRange() int {
	int n = 42;
	for int _, int v = range int[]{1} {
		restrictOpcode(20, SKIP);
		if v == 1 {
			n = 1;
		}
		return n;
	}
	return 0;
}
export fn InSwitch() int {
	int n = 42;
	switch 1 {
		case 1:
		restrictOpcode(20, SKIP);
		if true {
			n = 1;
		} else {
			n = 2;
		}
		default:
		n = 3;
	}
	return n;
}
"#;
    let m = source_module(source, &Registry::default()).unwrap();
    let bytes = binary::encode(&m).unwrap();
    for name in [
        "Fallback",
        "ThenReturn",
        "ElseReturn",
        "InRange",
        "InSwitch",
    ] {
        let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
        assert_eq!(
            vm.invoke(name, &[]).unwrap(),
            Some(Value::Int(42)),
            "{name}"
        );
    }
}

#[test]
fn nxsharp_library_can_declare_and_wrap_an_nsi_contract() {
    let source = r#"#registry
	0x0001:0x0002 Connect@1.0 (string) -> int = NSI_CONNECT
#end
export fn Connect(string address) int {
	return NSI_CONNECT(address);
}
"#;
    let m = nexa_compiler::compiler::compile_named_for_language(
        &[source],
        true,
        Some("example/network"),
        &[],
        &Registry::default(),
        Language::Sharp,
    )
    .unwrap();
    let bytes = binary::encode(&m).unwrap();
    let mut expected = m.clone();
    expected.language = nexa::Language::PlusPlus;
    assert_eq!(binary::decode(&bytes).unwrap(), expected);
    assert!(m
        .functions
        .iter()
        .flat_map(|f| &f.code)
        .any(|op| matches!(op, Op::CallNSI(_))));
}

// Phase 5: exact symbolic requests and isolated response channels.
#[cfg(feature = "runtime")]
fn nsi_runtime_fixture() -> (nexa::vm::Vm, Module) {
    let source = r#"#registry
	0x0001:0x0002 Echo@1.0 (int) -> int = NSI_ECHO
	0x0001:0x0002 async Read@1.0 (int) -> int = NSI_READ
	0x0001:0x0002 Notify@1.0 (int) -> void = NSI_NOTIFY
#end
state int count = 0;
fn Main() {}
export fn Sync() int {
	count = 10;
	count = NSI_ECHO(count);
	return count;
}
export async fn Async() int {
	count = 20;
	count = await NSI_READ(count);
	return count;
}
export fn Current() int {
	return count;
}
export fn Notify() {
	NSI_NOTIFY(1);
}
"#;
    let mut registry = Registry::default();
    let module = source_module(source, &registry).unwrap();
    for op in module.functions.iter().flat_map(|f| &f.code) {
        if let Op::CallNSI(contract) | Op::AwaitNSI(contract) = op {
            registry.register_nsi_function(contract.clone()).unwrap();
            registry
                .grant_nsi_function(ModuleIdentity::Application, contract)
                .unwrap();
        }
    }
    let bytes = binary::encode(&module).unwrap();
    let vm = nexa::vm::Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        nexa::vm::Limits::default(),
    )
    .unwrap();
    (vm, module)
}

#[cfg(feature = "runtime")]
#[test]
fn nsi_sync_response_and_rejection_are_transactional() {
    use nexa::vm::Execution;
    let (mut vm, module) = nsi_runtime_fixture();
    let entry = module
        .functions
        .iter()
        .find(|f| f.name == "Sync")
        .unwrap()
        .id;
    let Execution::AwaitingNSI(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected NSI request")
    };
    assert_eq!(request.function.symbol.name, "Echo");
    assert_eq!(request.args, vec![Value::Int(10)]);
    assert!(!request.function.asynchronous);
    assert!(vm.resume(request.sequence, Some(Value::Int(42))).is_err());
    assert!(vm.reject(request.sequence).is_err());
    assert!(vm
        .resume_nsi(request.sequence, Some(Value::Bool(true)))
        .is_err());
    assert!(vm.resume_nsi(request.sequence, None).is_err());
    assert!(vm.start(entry, &[]).is_err());
    vm.reject_nsi(request.sequence).unwrap();
    assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm
        .resume_nsi(request.sequence, Some(Value::Int(1)))
        .is_err());
    let Execution::AwaitingNSI(next) = vm.start(entry, &[]).unwrap() else {
        panic!()
    };
    assert_ne!(next.sequence, request.sequence);
    assert_eq!(
        vm.resume_nsi(next.sequence, Some(Value::Int(42))).unwrap(),
        Execution::Completed(Some(Value::Int(42)))
    );
    assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.pending_requests().is_empty());
}

#[cfg(feature = "runtime")]
#[test]
fn nsi_async_commits_before_wait_and_reject_preserves_commit() {
    use nexa::vm::Execution;
    let (mut vm, module) = nsi_runtime_fixture();
    let entry = module
        .functions
        .iter()
        .find(|f| f.name == "Async")
        .unwrap()
        .id;
    let Execution::AwaitingNSI(request) = vm.start(entry, &[]).unwrap() else {
        panic!()
    };
    assert!(request.function.asynchronous);
    assert_eq!(request.args, vec![Value::Int(20)]);
    assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(20)));
    vm.reject_nsi(request.sequence).unwrap();
    assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(20)));
    let Execution::AwaitingNSI(next) = vm.start(entry, &[]).unwrap() else {
        panic!()
    };
    assert_eq!(
        vm.resume_nsi(next.sequence, Some(Value::Int(99))).unwrap(),
        Execution::Completed(Some(Value::Int(99)))
    );
    assert!(vm.pending_requests().is_empty());
}

#[cfg(feature = "runtime")]
#[test]
fn nsi_restrictions_apply_before_provider_dispatch() {
    use nexa::vm::Execution;
    let (mut vm, module) = nsi_runtime_fixture();
    let notify = module
        .functions
        .iter()
        .find(|f| f.name == "Notify")
        .unwrap()
        .id;
    let sync = module
        .functions
        .iter()
        .find(|f| f.name == "Sync")
        .unwrap()
        .id;
    vm.restrict_opcode(None, RestrictionTarget::Opcode(79), RestrictionMode::Skip)
        .unwrap();
    assert_eq!(vm.start(notify, &[]).unwrap(), Execution::Completed(None));
    assert!(vm.start(sync, &[]).is_err()); // no fabricated return value
    vm.restrict_opcode(None, RestrictionTarget::Opcode(79), RestrictionMode::Trap)
        .unwrap();
    assert!(vm.start(notify, &[]).is_err());
    assert!(vm.pending_requests().is_empty());
}

// Phase 6: subscriptions are committed scheduler roots, not serializable IDs.
#[cfg(feature = "runtime")]
fn event_runtime_module() -> (Module, Registry, HostEvent, NsiEvent) {
    let source = r#"state int count = 0;
fn Main() {}
export fn Listen() {}
export fn RemoveHost() {}
export fn RemoveNSI() {}
export fn RemoveThenFail() {}
export fn ListenThenFail() {}
export fn Ephemeral() {}
export fn Current() int {
	return count;
}
export fn Increment() {
	count = count + 1;
}
fn Handle(int value) {
	count = count * 10 + value;
}
"#;
    let mut registry = Registry::default();
    let host = HostEvent {
        id: nexa::contracts::event_id("example/events", "Ready"),
        alias: "example/events".into(),
        name: "Ready".into(),
        args: vec![Type::Int],
    };
    let nsi = NsiEvent {
        symbol: symbol(),
        args: vec![Type::Int],
    };
    registry.register_host_event(host.clone()).unwrap();
    registry
        .grant_host_event(ModuleIdentity::Application, host.id)
        .unwrap();
    registry.register_nsi_event(nsi.clone()).unwrap();
    registry
        .grant_nsi_event(ModuleIdentity::Application, &nsi)
        .unwrap();
    let mut m = source_module(source, &registry).unwrap();
    let handler = m.functions.iter().find(|f| f.name == "Handle").unwrap().id;
    let host_slot = m.states.len() as u16;
    m.states.push(State {
        name: "hostSub".into(),
        initial: Value::NullReference(ReferenceType::HostSubscription),
        storage: Storage::State,
    });
    let nsi_slot = m.states.len() as u16;
    m.states.push(State {
        name: "nsiSub".into(),
        initial: Value::NullReference(ReferenceType::NsiSubscription),
        storage: Storage::State,
    });
    let failure = || {
        vec![
            Op::Const(Value::Int(1)),
            Op::Const(Value::Int(0)),
            Op::Div(Type::Int),
            Op::Pop,
            Op::Return,
        ]
    };
    for f in &mut m.functions {
        f.code = match f.name.as_str() {
            "Listen" => vec![
                Op::SubscribeHost(host.clone(), handler),
                Op::StoreState(host_slot),
                Op::SubscribeNSI(nsi.clone(), handler),
                Op::StoreState(nsi_slot),
                Op::Return,
            ],
            "RemoveHost" => vec![Op::LoadState(host_slot), Op::UnsubscribeHost, Op::Return],
            "RemoveNSI" => vec![Op::LoadState(nsi_slot), Op::UnsubscribeNSI, Op::Return],
            "RemoveThenFail" => [
                vec![Op::LoadState(host_slot), Op::UnsubscribeHost],
                failure(),
            ]
            .concat(),
            "ListenThenFail" => [
                vec![Op::SubscribeNSI(nsi.clone(), handler), Op::Pop],
                failure(),
            ]
            .concat(),
            "Ephemeral" => vec![
                Op::SubscribeNSI(nsi.clone(), handler),
                Op::UnsubscribeNSI,
                Op::Return,
            ],
            _ => continue,
        };
    }
    (m, registry, host, nsi)
}

#[cfg(feature = "runtime")]
fn event_runtime_fixture() -> (nexa::vm::Vm, HostEvent, NsiEvent) {
    let (m, registry, host, nsi) = event_runtime_module();
    let bytes = binary::encode(&m).unwrap();
    let vm = nexa::vm::Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        nexa::vm::Limits::default(),
    )
    .unwrap();
    (vm, host, nsi)
}

#[cfg(feature = "runtime")]
#[test]
fn system_events_are_typed_fifo_and_removable() {
    use nexa::vm::{Execution, SystemEvent};
    let (mut vm, host, nsi) = event_runtime_fixture();
    let host = SystemEvent::Host(host);
    let nsi = SystemEvent::Nsi(nsi);
    vm.invoke("Listen", &[]).unwrap();
    let h = vm
        .system_subscriptions()
        .find(|(_, e)| *e == &host)
        .unwrap()
        .0
        .clone();
    let n = vm
        .system_subscriptions()
        .find(|(_, e)| *e == &nsi)
        .unwrap()
        .0
        .clone();
    assert!(vm.enqueue_system_event(&h, &nsi, &[Value::Int(1)]).is_err());
    assert!(vm
        .enqueue_system_event(&h, &host, &[Value::Bool(true)])
        .is_err());
    assert!(vm.enqueue_system_event(&h, &host, &[]).is_err());
    let (mut foreign, _, _) = event_runtime_fixture();
    foreign.invoke("Listen", &[]).unwrap();
    assert!(foreign
        .enqueue_system_event(&h, &host, &[Value::Int(1)])
        .is_err());
    for (handle, event, digit) in [(&h, &host, 1), (&n, &nsi, 2), (&h, &host, 3)] {
        vm.enqueue_system_event(handle, event, &[Value::Int(digit)])
            .unwrap();
    }
    for expected in [1, 12, 123] {
        assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
        assert_eq!(
            vm.invoke("Current", &[]).unwrap(),
            Some(Value::Int(expected))
        );
    }
    vm.enqueue_system_event(&h, &host, &[Value::Int(4)])
        .unwrap();
    vm.invoke("RemoveHost", &[]).unwrap();
    assert!(vm.poll().unwrap().is_none());
    assert!(vm
        .enqueue_system_event(&h, &host, &[Value::Int(1)])
        .is_err());
    assert!(vm.invoke("RemoveHost", &[]).is_err());
    vm.invoke("RemoveNSI", &[]).unwrap();
    assert_eq!(vm.system_subscriptions().count(), 0);
    assert!(vm.enqueue_system_event(&n, &nsi, &[Value::Int(1)]).is_err());
    vm.invoke("Listen", &[]).unwrap();
    assert!(vm
        .enqueue_system_event(&h, &host, &[Value::Int(1)])
        .is_err());
}

#[cfg(feature = "runtime")]
#[test]
fn system_subscription_actions_follow_turn_commit() {
    use nexa::vm::{Execution, SystemEvent};
    let (mut vm, host, _) = event_runtime_fixture();
    let host = SystemEvent::Host(host);
    assert!(vm.invoke("ListenThenFail", &[]).is_err());
    assert_eq!(vm.system_subscriptions().count(), 0);
    vm.invoke("Ephemeral", &[]).unwrap();
    assert_eq!(vm.system_subscriptions().count(), 0);
    vm.invoke("Listen", &[]).unwrap();
    let h = vm
        .system_subscriptions()
        .find(|(_, e)| *e == &host)
        .unwrap()
        .0
        .clone();
    vm.enqueue_system_event(&h, &host, &[Value::Int(7)])
        .unwrap();
    assert!(vm.invoke("RemoveThenFail", &[]).is_err());
    assert_eq!(vm.system_subscriptions().count(), 2);
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(7)));
}

#[cfg(feature = "runtime")]
#[test]
fn system_event_handlers_retain_local_stack_restrictions() {
    use nexa::execution::{ContextMember, VStackDescriptor, Visibility};
    use nexa::vm::{Execution, Limits, SystemEvent, Vm};
    let (mut m, registry, _, nsi) = event_runtime_module();
    let entry = Id::symbol("fn", "WorkerEntry");
    let descriptor = Id::symbol("vstack", "EventWorker");
    let handler = m.functions.iter().find(|f| f.name == "Handle").unwrap().id;
    m.execution.vstacks.push(VStackDescriptor {
        id: descriptor,
        name: "EventWorker".into(),
        version: SymbolVersion::INITIAL,
        entry,
        members: vec![ContextMember {
            target: entry,
            visibility: Visibility::Public,
        }],
    });
    // Tighten the local policy *after* subscribing. A snapshot of the old
    // restrictions or dispatch on the unrestricted main stack must fail this test.
    m.functions.push(Function {
        id: entry,
        name: "WorkerEntry".into(),
        exported: false,
        signature: Signature {
            args: vec![],
            result: None,
        },
        owner: None,
        asynchronous: true,
        locals: vec![],
        code: vec![
            Op::SubscribeNSI(nsi.clone(), handler),
            Op::Pop,
            Op::RestrictOpcode(
                RestrictionTarget::Opcode(binary::opcode_tag(&Op::Add(Type::Int))),
                RestrictionMode::Trap,
            ),
            Op::Return,
        ],
    });
    let listen = m.functions.iter_mut().find(|f| f.name == "Listen").unwrap();
    listen.code = vec![Op::VStackCreate(descriptor), Op::VStackStart, Op::Return];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    vm.invoke("Listen", &[]).unwrap();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    let handle = vm.system_subscriptions().next().unwrap().0.clone();
    vm.enqueue_system_event(&handle, &SystemEvent::Nsi(nsi), &[Value::Int(3)])
        .unwrap();
    assert!(vm.poll().unwrap_err().contains("restricted opcode"));
    assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(0)));
    vm.invoke("Increment", &[]).unwrap(); // the main stack was not restricted
    assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(1)));
}

#[cfg(feature = "runtime")]
#[test]
fn system_events_consume_memory_and_reject_failed_admission() {
    use nexa::vm::SystemEvent;
    let (mut vm, host, _) = event_runtime_fixture();
    let baseline = vm.shared_memory_used().unwrap();
    vm.invoke("Listen", &[]).unwrap();
    let subscribed = vm.shared_memory_used().unwrap();
    assert!(subscribed > baseline);
    let event = SystemEvent::Host(host);
    let handle = vm
        .system_subscriptions()
        .find(|(_, e)| *e == &event)
        .unwrap()
        .0
        .clone();
    vm.set_shared_memory_budget(Some(subscribed)).unwrap();
    assert!(vm
        .enqueue_system_event(&handle, &event, &[Value::Int(1)])
        .is_err());
    vm.set_shared_memory_budget(None).unwrap();
    assert!(vm.poll().unwrap().is_none());
    vm.enqueue_system_event(&handle, &event, &[Value::Int(1)])
        .unwrap();
    assert!(vm.shared_memory_used().unwrap() > subscribed);
    vm.invoke("RemoveHost", &[]).unwrap();
    assert!(vm.shared_memory_used().unwrap() < subscribed);
    assert!(vm.poll().unwrap().is_none());
}

// Qualification: privileges belong to the module that contains the instruction,
// not to the importing module or another module with the same contract.
#[test]
fn system_grants_do_not_cross_module_boundaries() {
    use nexa_compiler::compiler::assembly;
    let mut registry = Registry::default();
    let host = HostEvent {
        id: nexa::contracts::event_id("example/events", "Ready"),
        alias: "example/events".into(),
        name: "Ready".into(),
        args: vec![Type::Int],
    };
    registry.register_host_event(host.clone()).unwrap();
    let lib = assembly::compile(
        &[r#"
        registry { 0xB:0xC Test@1.0 (int) -> void = SEND
                   0xB:0xC event Test@1.0 (int) = DATA }
        export fn Send() -> void { Const 1; CallNSI SEND; Return; }
        export fn Listen() -> void {
            SubscribeNSI DATA, Handle; UnsubscribeNSI;
            SubscribeHost "example/events", Ready, Handle; UnsubscribeHost; Return;
        }
        fn Handle(int) -> void { Return; }
    "#],
        true,
        Some("example/system"),
        &[],
        &registry,
        None,
    )
    .unwrap();
    let function = lib
        .functions
        .iter()
        .flat_map(|f| &f.code)
        .find_map(|op| match op {
            Op::CallNSI(f) => Some(f.clone()),
            _ => None,
        })
        .unwrap();
    let event = lib
        .functions
        .iter()
        .flat_map(|f| &f.code)
        .find_map(|op| match op {
            Op::SubscribeNSI(e, _) => Some(e.clone()),
            _ => None,
        })
        .unwrap();
    registry.register_nsi_function(function.clone()).unwrap();
    registry.register_nsi_event(event.clone()).unwrap();
    let libs = [("example/system".into(), binary::encode(&lib).unwrap())];
    let root = assembly::compile(
        &[r#"
        fn Main() -> void { CallImport "example/system", Listen; Return; }
        export fn Send() -> void { CallImport "example/system", Send; Return; }
    "#],
        false,
        None,
        &libs,
        &registry,
        None,
    )
    .unwrap();
    let bytes = binary::encode(&root).unwrap();
    registry
        .grant_nsi_function(ModuleIdentity::Application, &function)
        .unwrap();
    registry
        .grant_nsi_event(ModuleIdentity::Application, &event)
        .unwrap();
    registry
        .grant_host_event(ModuleIdentity::Application, host.id)
        .unwrap();
    assert!(Program::link_with_registry(&bytes, &libs, &registry).is_err());
    let owner = ModuleIdentity::Library("example/system".into());
    registry.grant_nsi_event(owner.clone(), &event).unwrap();
    assert!(Program::link_with_registry(&bytes, &libs, &registry).is_err());
    registry.grant_host_event(owner.clone(), host.id).unwrap();
    let denied = Program::link_with_registry(&bytes, &libs, &registry).unwrap();
    assert!(denied
        .resolve_nsi_function(1, &function)
        .unwrap_err()
        .contains("not granted"));
    #[cfg(feature = "runtime")]
    {
        let mut vm = nexa::vm::Vm::new(denied, nexa::vm::Limits::default()).unwrap();
        let entry = root.functions.iter().find(|f| f.name == "Send").unwrap().id;
        assert!(vm.start(entry, &[]).unwrap_err().contains("not granted"));
        assert!(vm.pending_requests().is_empty());
    }
    registry.grant_nsi_function(owner, &function).unwrap();
    let program = Program::link_with_registry(&bytes, &libs, &registry).unwrap();
    #[cfg(feature = "runtime")]
    {
        let mut vm = nexa::vm::Vm::new(program, nexa::vm::Limits::default()).unwrap();
        let entry = root.functions.iter().find(|f| f.name == "Send").unwrap().id;
        let nexa::vm::Execution::AwaitingNSI(request) = vm.start(entry, &[]).unwrap() else {
            panic!("expected library NSI call")
        };
        vm.resume_nsi(request.sequence, None).unwrap();
        vm.restrict_opcode(
            None,
            RestrictionTarget::Opcode(binary::opcode_tag(&Op::CallNSI(function))),
            RestrictionMode::Trap,
        )
        .unwrap();
        assert!(vm
            .start(entry, &[])
            .unwrap_err()
            .contains("restricted opcode"));
        assert!(vm.pending_requests().is_empty());
    }
    #[cfg(not(feature = "runtime"))]
    drop(program);
}

#[cfg(feature = "runtime")]
#[test]
fn opcode_and_feature_restrictions_survive_failed_turns() {
    let source = r#"fn Main() {}
state int count = 0;
export fn Fail() int {
	count = 7;
	restrictOpcode(20, TRAP);
	restrictFeature(0, TRAP);
	return 1 / countZero();
}
fn countZero() int {
	return 0;
}
export fn Current() int {
	return count;
}
export fn Conditional() int {
	int n = 42;
	if true {
		n = 1;
	}
	return n;
}
export fn Query() bool {
	return featureAvailable(0);
}
export fn Weaken() {
	restrictOpcode(20, SKIP);
	restrictFeature(0, SKIP);
}
"#;
    let bytes = binary::encode(&source_module(source, &Registry::default()).unwrap()).unwrap();
    let mut vm = nexa::vm::Vm::new(
        Program::link(&bytes, &[]).unwrap(),
        nexa::vm::Limits::default(),
    )
    .unwrap();
    assert_eq!(vm.invoke("Conditional", &[]).unwrap(), Some(Value::Int(1)));
    assert_eq!(vm.invoke("Query", &[]).unwrap(), Some(Value::Bool(true)));
    assert!(vm.invoke("Fail", &[]).is_err());
    assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(0)));
    vm.invoke("Weaken", &[]).unwrap();
    for name in ["Conditional", "Query"] {
        assert!(vm
            .invoke(name, &[])
            .unwrap_err()
            .contains("restricted opcode"));
    }
    // Policies are VM-local, not global process state.
    let mut other = nexa::vm::Vm::new(
        Program::link(&bytes, &[]).unwrap(),
        nexa::vm::Limits::default(),
    )
    .unwrap();
    assert_eq!(other.invoke("Query", &[]).unwrap(), Some(Value::Bool(true)));
    assert_eq!(
        other.invoke("Conditional", &[]).unwrap(),
        Some(Value::Int(1))
    );
}

#[cfg(feature = "runtime")]
#[test]
fn subscription_handles_do_not_transfer_module_ownership() {
    use nexa::vm::{Limits, Vm};
    use nexa_compiler::compiler::assembly;
    let mut registry = Registry::default();
    let host = HostEvent {
        id: nexa::contracts::event_id("example/events", "Ready"),
        alias: "example/events".into(),
        name: "Ready".into(),
        args: vec![Type::Int],
    };
    registry.register_host_event(host.clone()).unwrap();
    let lib = assembly::compile(&[r#"
        registry { 0xB:0xC event Test@1.0 (int) = DATA }
        export fn HostListen() -> HostSubscription { SubscribeHost "example/events", Ready, Handle; Return; }
        export fn NsiListen() -> NsiSubscription { SubscribeNSI DATA, Handle; Return; }
        export fn HostRemove(HostSubscription) -> void { LoadLocal 0; UnsubscribeHost; Return; }
        export fn NsiRemove(NsiSubscription) -> void { LoadLocal 0; UnsubscribeNSI; Return; }
        fn Handle(int) -> void { Return; }
    "#], true, Some("example/owner"), &[], &registry, None).unwrap();
    let nsi = lib
        .functions
        .iter()
        .flat_map(|f| &f.code)
        .find_map(|op| match op {
            Op::SubscribeNSI(e, _) => Some(e.clone()),
            _ => None,
        })
        .unwrap();
    registry.register_nsi_event(nsi.clone()).unwrap();
    for identity in [
        ModuleIdentity::Application,
        ModuleIdentity::Library("example/owner".into()),
    ] {
        registry
            .grant_host_event(identity.clone(), host.id)
            .unwrap();
        registry.grant_nsi_event(identity, &nsi).unwrap();
    }
    let libs = [("example/owner".into(), binary::encode(&lib).unwrap())];
    let root = assembly::compile(&[r#"
        fn Main() -> void { Return; }
        export fn ForeignHostRemove() -> void { CallImport "example/owner", HostListen; UnsubscribeHost; Return; }
        export fn ForeignNsiRemove() -> void { CallImport "example/owner", NsiListen; UnsubscribeNSI; Return; }
        export fn OwnerRemove() -> void {
            CallImport "example/owner", HostListen; CallImport "example/owner", HostRemove;
            CallImport "example/owner", NsiListen; CallImport "example/owner", NsiRemove;
            Return;
        }
        export fn Listen() -> void {
            CallImport "example/owner", HostListen; Pop;
            CallImport "example/owner", NsiListen; Pop; Return;
        }
    "#], false, None, &libs, &registry, None).unwrap();
    let bytes = binary::encode(&root).unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &libs, &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    for name in ["ForeignHostRemove", "ForeignNsiRemove"] {
        assert!(vm
            .invoke(name, &[])
            .unwrap_err()
            .contains("unowned system subscription"));
        assert_eq!(vm.system_subscriptions().count(), 0);
    }
    vm.invoke("OwnerRemove", &[]).unwrap();
    assert_eq!(vm.system_subscriptions().count(), 0);
    vm.invoke("Listen", &[]).unwrap();
    assert_eq!(vm.system_subscriptions().count(), 2);
    for name in ["ForeignHostRemove", "ForeignNsiRemove"] {
        assert!(vm
            .invoke(name, &[])
            .unwrap_err()
            .contains("unowned system subscription"));
        assert_eq!(vm.system_subscriptions().count(), 2);
    }
}

#[test]
fn system_grants_are_exact_across_registered_versions_and_overloads() {
    let mut registry = Registry::default();
    let base = contract();
    let mut version = base.clone();
    version.symbol.version = SymbolVersion { major: 2, minor: 0 };
    let mut mode = base.clone();
    mode.asynchronous = true;
    let mut overload = base.clone();
    overload.signature.args = vec![Type::Bool];
    for f in [&base, &version, &mode, &overload] {
        registry.register_nsi_function((*f).clone()).unwrap();
    }
    registry
        .grant_nsi_function(ModuleIdentity::Application, &base)
        .unwrap();
    assert!(registry.nsi_function_allowed(&ModuleIdentity::Application, &base));
    for f in [&version, &mode, &overload] {
        assert!(!registry.nsi_function_allowed(&ModuleIdentity::Application, f));
    }
    let mut event = NsiEvent {
        symbol: base.symbol.clone(),
        args: vec![Type::Int],
    };
    registry.register_nsi_event(event.clone()).unwrap();
    assert!(!registry.nsi_event_allowed(&ModuleIdentity::Application, &event));
    registry
        .grant_nsi_event(ModuleIdentity::Application, &event)
        .unwrap();
    event.symbol.version = version.symbol.version;
    registry.register_nsi_event(event.clone()).unwrap();
    assert!(!registry.nsi_event_allowed(&ModuleIdentity::Application, &event));
}

#[cfg(feature = "runtime")]
#[test]
fn nsi_contracts_query_actual_provider_and_grant() {
    use nexa::vm::{Execution, Limits, Vm};
    let source = r#"#registry
	0x0001:0x0002 Echo@1.0 (int) -> int = NSI_ECHO
	0x0001:0x0002 async Later@1.0 (int) -> int = NSI_LATER
#end
fn Main() {}
export fn Available() bool {
	return nsi_fn_available(NSI_ECHO);
}
export fn Guarded() int {
	if nsi_fn_available(NSI_ECHO) {
		return NSI_ECHO(42);
	}
	return 0;
}
export async fn GuardedAsync() int {
	if nsi_fn_available(NSI_LATER) {
		return await NSI_LATER(42);
	}
	return 0;
}
export fn Unchecked() int {
	return NSI_ECHO(42);
}
"#;
    let module = source_module(source, &Registry::default()).unwrap();
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    let echo = module
        .functions
        .iter()
        .flat_map(|f| &f.code)
        .find_map(|op| {
            if let Op::CallNSI(contract) = op {
                Some(contract.clone())
            } else {
                None
            }
        })
        .unwrap();
    let later = module
        .functions
        .iter()
        .flat_map(|f| &f.code)
        .find_map(|op| {
            if let Op::AwaitNSI(contract) = op {
                Some(contract.clone())
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(binary::opcode_tag(&Op::CallNSI(echo.clone())), 79);
    assert_eq!(binary::opcode_tag(&Op::AwaitNSI(later.clone())), 80);
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(vm.invoke("Guarded", &[]).unwrap(), Some(Value::Int(0)));
    assert_eq!(vm.invoke("GuardedAsync", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm.invoke("Unchecked", &[]).is_err());

    let mut registry = Registry::default();
    registry.register_nsi_function(echo.clone()).unwrap();
    registry.register_nsi_function(later.clone()).unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert!(vm
        .invoke("Unchecked", &[])
        .unwrap_err()
        .contains("not granted"));
    registry
        .grant_nsi_function(ModuleIdentity::Application, &echo)
        .unwrap();
    registry
        .grant_nsi_function(ModuleIdentity::Application, &later)
        .unwrap();

    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    vm.set_nsi_providers(vec![]).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(vm.invoke("GuardedAsync", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm.invoke("Unchecked", &[]).is_err());

    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let mut incompatible = echo.clone();
    incompatible.signature.result = Some(Type::Bool);
    vm.set_nsi_providers(vec![incompatible, later.clone()])
        .unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert!(vm.invoke("Unchecked", &[]).is_err());

    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    vm.set_nsi_providers(vec![echo.clone(), later.clone()])
        .unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    for (name, expected) in [("Guarded", &echo), ("GuardedAsync", &later)] {
        let Execution::AwaitingNSI(request) = vm.start(Id::symbol("function", name), &[]).unwrap()
        else {
            panic!("expected NSI request")
        };
        assert_eq!(&request.function, expected);
        assert_eq!(request.args, vec![Value::Int(42)]);
        assert_eq!(
            vm.resume_nsi(request.sequence, Some(Value::Int(42)))
                .unwrap(),
            Execution::Completed(Some(Value::Int(42)))
        );
    }
    vm.restrict_opcode(None, RestrictionTarget::Opcode(79), RestrictionMode::Trap)
        .unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(vm.invoke("Guarded", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm
        .invoke("Unchecked", &[])
        .unwrap_err()
        .contains("restricted opcode"));

    assert!(source_module(
        &source.replace("0x0001:0x0002 Echo", "optional 0x0001:0x0002 Echo"),
        &Registry::default()
    )
    .is_err());
    assert!(source_module(
        &source.replace("nsi_fn_available(NSI_ECHO)", "nsi_fn_available(MISSING)"),
        &Registry::default()
    )
    .is_err());
    assert!(source_module(
        &source.replace("nsi_fn_available(", "available("),
        &Registry::default()
    )
    .is_err());
}

#[test]
fn symbolic_vm_feature_queries_are_static_and_roundtrip() {
    use nexa::vm::{Limits, Vm};
    let source = r#"fn Main() {}
export fn Integer() bool {
	return vm_feature_available(int);
}
export fn MapType() bool {
	return vm_feature_available(map);
}
export fn FutureType() bool {
	return vm_feature_available(float32);
}
export fn LoopType() bool {
	return vm_feature_available("loop.for");
}
export fn Module() bool {
	return vm_feature_available("std/convert");
}
export fn Function() bool {
	return vm_feature_available("std/convert", "IntToString");
}
export fn MissingFunction() bool {
	return vm_feature_available("std/convert", "Missing");
}
export fn MissingModule() bool {
	return vm_feature_available("std/fs");
}
export fn OverrideModule() bool {
	return vm_feature_available("test/feature");
}
export fn OverrideFunction() bool {
	return vm_feature_available("test/feature", "Ready");
}
"#;
    let host = HostFunction {
        id: nexa::contracts::event_id("test/feature", "Ready"),
        alias: "test/feature".into(),
        name: "Ready".into(),
        signature: Signature {
            args: vec![],
            result: None,
        },
    };
    let mut registry = Registry::default();
    registry.register_function(host.clone()).unwrap();
    let m = source_module(source, &registry).unwrap();
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    for name in ["Integer", "MapType", "LoopType", "Module", "Function"] {
        assert_eq!(
            vm.invoke(name, &[]).unwrap(),
            Some(Value::Bool(true)),
            "{name}"
        );
    }
    assert_eq!(
        vm.invoke("FutureType", &[]).unwrap(),
        Some(Value::Bool(!cfg!(feature = "without-float32")))
    );
    for name in [
        "MissingFunction",
        "MissingModule",
        "OverrideModule",
        "OverrideFunction",
    ] {
        assert_eq!(
            vm.invoke(name, &[]).unwrap(),
            Some(Value::Bool(false)),
            "{name}"
        );
    }
    vm.register_host_override(&host, |_| Ok(None)).unwrap();
    assert_eq!(
        vm.invoke("OverrideModule", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("OverrideFunction", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    vm.restrict_opcode(
        None,
        RestrictionTarget::Opcode(binary::opcode_tag(&Op::CallImport(host.id))),
        RestrictionMode::Trap,
    )
    .unwrap();
    assert_eq!(
        vm.invoke("Function", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(vm.invoke("Module", &[]).unwrap(), Some(Value::Bool(false)));
    for operand in ["42", "true", "unknown", "\"std/convert\", 42"] {
        assert!(source_module(
            &source.replace(
                "vm_feature_available(int)",
                &format!("vm_feature_available({operand})")
            ),
            &registry
        )
        .is_err());
    }
}

#[test]
fn malformed_symbolic_vm_feature_operands_are_rejected() {
    let mut m = app();
    for operands in [
        vec![],
        vec![0],
        vec![3, b'x'],
        vec![1, 0xff],
        vec![2, b'x'],
        vec![0, b'x'],
    ] {
        set_main(
            &mut m,
            vec![
                Op::Feature(features::VM_FEATURE_AVAILABLE, operands),
                Op::Pop,
                Op::Return,
            ],
        );
        assert!(verifier::verify(&m).is_err());
    }
}

#[cfg(feature = "runtime")]
#[test]
fn nsi_availability_respects_compiler_profile_even_with_a_provider() {
    use nexa::vm::{Limits, Vm};
    let source = r#"#registry
	0x0001:0x0002 Echo@1.0 (int) -> int = NSI_ECHO
#end
fn Main() {}
export fn Available() bool {
	return nsi_fn_available(NSI_ECHO);
}
"#;
    let mut registry = Registry::default();
    let baseline = source_module(source, &registry).unwrap();
    let contract = baseline
        .functions
        .iter()
        .flat_map(|f| &f.code)
        .find_map(|op| {
            if let Op::Feature(id, operands) = op {
                if *id == nexa::features::NSI_AVAILABLE {
                    return Some(binary::decode_nsi_contract(operands).unwrap());
                }
            }
            None
        })
        .unwrap();
    registry.register_nsi_function(contract.clone()).unwrap();
    registry
        .grant_nsi_function(ModuleIdentity::Application, &contract)
        .unwrap();
    assert_eq!(
        nexa_compiler::compiler::compile_with_feature_profile(
            &[source],
            false,
            None,
            &[],
            &registry,
            nexa::Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &["int".into()]
        )
        .unwrap_err(),
        "line 2: feature disabled by compiler profile: int"
    );
    for disabled in [vec![], vec![String::from("nsi")]] {
        let module = nexa_compiler::compiler::compile_with_feature_profile(
            &[source],
            false,
            None,
            &[],
            &registry,
            nexa::Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &disabled,
        )
        .unwrap();
        let bytes = binary::encode(&module).unwrap();
        let mut vm = Vm::new(
            Program::link_with_registry(&bytes, &[], &registry).unwrap(),
            Limits::default(),
        )
        .unwrap();
        vm.set_nsi_providers(vec![contract.clone()]).unwrap();
        assert_eq!(
            vm.invoke("Available", &[]).unwrap(),
            Some(Value::Bool(disabled.is_empty()))
        );
        vm.disable_features(&["int".into()]).unwrap();
        assert_eq!(
            vm.invoke("Available", &[]).unwrap(),
            Some(Value::Bool(false))
        );
    }
}

#[cfg(feature = "runtime")]
#[test]
fn vm_profile_restricts_nsi_and_await_without_changing_opcode_policy() {
    use nexa::vm::{Limits, Vm};
    let source = r#"#registry
	0x0001:0x0002 Echo@1.0 (int) -> int = NSI_ECHO
#end
fn Main() {}
export fn Available() bool {
	return nsi_fn_available(NSI_ECHO);
}
export fn Named() bool {
	return vm_feature_available("nsi");
}
export fn AwaitAvailable() bool {
	return vm_feature_available("await");
}
export fn Unchecked() int {
	return NSI_ECHO(42);
}
async fn Inner() int {
	return 42;
}
export async fn Outer() int {
	return await Inner();
}
"#;
    let mut registry = Registry::default();
    let m = source_module(source, &registry).unwrap();
    let contract = m
        .functions
        .iter()
        .flat_map(|f| &f.code)
        .find_map(|op| {
            if let Op::CallNSI(contract) = op {
                Some(contract.clone())
            } else {
                None
            }
        })
        .unwrap();
    registry.register_nsi_function(contract.clone()).unwrap();
    registry
        .grant_nsi_function(ModuleIdentity::Application, &contract)
        .unwrap();
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    vm.set_nsi_providers(vec![contract]).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(vm.invoke("Named", &[]).unwrap(), Some(Value::Bool(true)));
    assert_eq!(vm.invoke("Outer", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm
        .disable_features(&["nsi".into(), "unknown-feature".into()])
        .is_err());
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    vm.disable_features(&["nsi".into(), "await".into()])
        .unwrap();
    vm.disable_features(&[]).unwrap();
    vm.disable_features(&["nsi".into()]).unwrap();
    for query in ["Available", "Named", "AwaitAvailable"] {
        assert_eq!(vm.invoke(query, &[]).unwrap(), Some(Value::Bool(false)));
    }
    assert!(vm
        .invoke("Unchecked", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: nsi"));
    assert!(vm
        .invoke("Outer", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: await"));
    vm.disable_features(&["async".into()]).unwrap();
    assert!(vm
        .invoke("Outer", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: async"));
    assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
}

#[cfg(feature = "runtime")]
#[test]
fn vm_profile_blocks_execution_of_already_linked_libraries() {
    use nexa::vm::{Limits, Vm};
    use nexa_compiler::compiler;
    let registry = Registry::default();
    let library = compiler::compile_named_for_language(
        &["export fn Read() int {\n\treturn 42;\n}\n"],
        true,
        Some("demo/feature"),
        &[],
        &registry,
        Language::PlusPlus,
    )
    .unwrap();
    let libs = vec![("demo/feature".into(), binary::encode(&library).unwrap())];
    let source = r#"@use demo "demo/feature"
fn Main() {}
export fn Available() bool {
	return vm_feature_available("demo/feature", "Read");
}
export fn Read() int {
	return demo::Read();
}
"#;
    let app = compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &libs,
        &registry,
        Language::PlusPlus,
    )
    .unwrap();
    let bytes = binary::encode(&app).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    vm.disable_features(&["dynlibs".into()]).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert!(vm
        .invoke("Read", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: dynlibs"));
    assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
}

#[cfg(feature = "runtime")]
#[test]
fn vm_profile_blocks_new_and_queued_nsi_events() {
    use nexa::vm::{Execution, SystemEvent};
    let (mut vm, host, nsi) = event_runtime_fixture();
    let host = SystemEvent::Host(host);
    let nsi = SystemEvent::Nsi(nsi);
    vm.invoke("Listen", &[]).unwrap();
    let h = vm
        .system_subscriptions()
        .find(|(_, e)| *e == &host)
        .unwrap()
        .0
        .clone();
    let n = vm
        .system_subscriptions()
        .find(|(_, e)| *e == &nsi)
        .unwrap()
        .0
        .clone();
    vm.enqueue_system_event(&n, &nsi, &[Value::Int(1)]).unwrap();
    vm.disable_features(&["nsi".into()]).unwrap();
    assert!(vm
        .enqueue_system_event(&n, &nsi, &[Value::Int(2)])
        .unwrap_err()
        .contains("feature disabled by VM profile: nsi"));
    assert!(vm
        .poll()
        .unwrap_err()
        .contains("feature disabled by VM profile: nsi"));
    assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(0)));
    vm.enqueue_system_event(&h, &host, &[Value::Int(3)])
        .unwrap();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(3)));
}

#[cfg(feature = "runtime")]
#[test]
fn vm_datatype_profile_checks_bytecode_and_symbolic_queries() {
    use nexa::vm::{Limits, Vm};
    let source = r#"fn Main() {}
export fn Integer() bool {
	return vm_feature_available(int);
}
export fn ConvertInt() bool {
	return vm_feature_available("std/convert", "IntToString");
}
export fn ConvertBool() bool {
	return vm_feature_available("std/convert", "BoolToString");
}
export fn ConvertModule() bool {
	return vm_feature_available("std/convert");
}
export fn UseInt() int {
	return 42;
}
export fn Literal() {}
export fn Guarded() {}
"#;
    let mut m = source_module(source, &Registry::default()).unwrap();
    m.functions
        .iter_mut()
        .find(|f| f.name == "Literal")
        .unwrap()
        .code = vec![Op::Const(Value::Int(42)), Op::Pop, Op::Return];
    m.functions
        .iter_mut()
        .find(|f| f.name == "Guarded")
        .unwrap()
        .code = vec![
        Op::Feature(
            features::VM_FEATURE_AVAILABLE,
            features::CapabilityQuery::Named("int").encode().unwrap(),
        ),
        Op::JumpFalse(4),
        Op::Const(Value::Int(42)),
        Op::Pop,
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("UseInt", &[]).unwrap(), Some(Value::Int(42)));
    assert_eq!(vm.invoke("Literal", &[]).unwrap(), None);
    assert_eq!(vm.invoke("Guarded", &[]).unwrap(), None);
    vm.disable_features(&["int".into()]).unwrap();
    vm.disable_features(&["int".into()]).unwrap();
    for name in ["Integer", "ConvertInt"] {
        assert_eq!(vm.invoke(name, &[]).unwrap(), Some(Value::Bool(false)));
    }
    for name in ["ConvertBool", "ConvertModule"] {
        assert_eq!(vm.invoke(name, &[]).unwrap(), Some(Value::Bool(true)));
    }
    for name in ["Literal", "UseInt"] {
        assert!(vm
            .invoke(name, &[])
            .unwrap_err()
            .contains("feature disabled by VM profile: int"));
    }
    assert_eq!(vm.invoke("Guarded", &[]).unwrap(), None);
    vm.disable_features(&["string".into()]).unwrap();
    assert_eq!(
        vm.invoke("ConvertModule", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(vm.invoke("Integer", &[]).unwrap(), Some(Value::Bool(false)));
}

#[cfg(feature = "runtime")]
#[test]
fn vm_datatype_profile_applies_to_paused_operand_stack() {
    use nexa::vm::{Execution, Limits, Vm};
    let mut m = source_module("fn Main() {}\nexport fn Work() {}\n", &Registry::default()).unwrap();
    let function = m.functions.iter_mut().find(|f| f.name == "Work").unwrap();
    function.code = vec![Op::Const(Value::Int(42)), Op::Pop, Op::Return];
    let id = function.id;
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(
        Program::link(&bytes, &[]).unwrap(),
        Limits {
            fuel: 1,
            ..Limits::default()
        },
    )
    .unwrap();
    assert_eq!(vm.start(id, &[]).unwrap(), Execution::Paused);
    vm.disable_features(&["int".into()]).unwrap();
    assert!(vm
        .resume_execution()
        .unwrap_err()
        .contains("feature disabled by VM profile: int"));
}

#[cfg(feature = "runtime")]
#[test]
fn vm_profile_distinguishes_all_four_source_loop_forms() {
    use nexa::vm::{Limits, Vm};
    let source = r#"fn Main() {}
export fn Counted() {
	for int i = 0; i < 1; i++ {
	}
}
export fn Conditional() {
	for false {
	}
}
export fn Unlimited() {
	for {
		break;
	}
}
export fn Range() {
	for int i = range int[]{} {
	}
}
export fn Available() bool {
	return vm_feature_available("loop.for");
}
"#;
    let module = source_module(source, &Registry::default()).unwrap();
    assert_eq!(module.execution.loop_regions.len(), 4);
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    let forms = [
        ("Counted", "loop.for"),
        ("Conditional", "loop.conditional"),
        ("Unlimited", "loop.unlimited"),
        ("Range", "loop.range"),
    ];
    for (disabled_function, disabled) in forms {
        let mut vm = Vm::new_with_capabilities(
            Program::link(&bytes, &[]).unwrap(),
            Limits::default(),
            nexa::vm::HostCapabilities {
                trusted_source_metadata: true,
                ..Default::default()
            },
        )
        .unwrap();
        vm.disable_features(&[disabled.into()]).unwrap();
        for (function, _) in forms {
            if function == disabled_function {
                assert!(vm
                    .invoke(function, &[])
                    .unwrap_err()
                    .contains(&format!("feature disabled by VM profile: {disabled}")));
            } else {
                assert_eq!(vm.invoke(function, &[]).unwrap(), None);
            }
        }
        assert_eq!(
            vm.invoke("Available", &[]).unwrap(),
            Some(Value::Bool(disabled != "loop.for"))
        );
    }
    let mut invalid = module.clone();
    invalid.execution.loop_regions[0].end = invalid.execution.loop_regions[0].entry;
    assert!(binary::encode(&invalid).is_err());
}

#[cfg(feature = "runtime")]
#[test]
fn vm_loop_profile_applies_to_a_paused_loop_body() {
    use nexa::vm::{Execution, Limits, Vm};
    let source = "fn Main() {}\nexport fn Work() {\n\tfor {\n\t\tbreak;\n\t}\n}\n";
    let module = source_module(source, &Registry::default()).unwrap();
    let target = module
        .functions
        .iter()
        .find(|f| f.name == "Work")
        .unwrap()
        .id;
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(
        Program::link(&bytes, &[]).unwrap(),
        Limits {
            fuel: 1,
            ..Limits::default()
        },
    )
    .unwrap();
    assert_eq!(vm.start(target, &[]).unwrap(), Execution::Paused);
    vm.disable_features(&["loop.unlimited".into()]).unwrap();
    assert!(vm
        .resume_execution()
        .unwrap_err()
        .contains("feature disabled by VM profile: loop.unlimited"));
}

#[cfg(feature = "runtime")]
#[test]
fn application_loop_profile_is_enforced_in_linked_library() {
    use nexa::vm::{Limits, Vm};
    use nexa_compiler::compiler;
    let registry = Registry::default();
    let library = compiler::compile_named_for_language(
        &["export fn Work() {\n\tfor {\n\t\tbreak;\n\t}\n}\n"],
        true,
        Some("demo/loops"),
        &[],
        &registry,
        Language::PlusPlus,
    )
    .unwrap();
    let libs = vec![("demo/loops".into(), binary::encode(&library).unwrap())];
    let source = "@use demo \"demo/loops\"\nfn Main() {}\nexport fn Work() {\n\tdemo::Work();\n}\n";
    let module = compiler::compile_with_feature_profile(
        &[source],
        false,
        None,
        &libs,
        &registry,
        Language::PlusPlus,
        None,
        None,
        &[],
        &[],
        &["loop.unlimited".into()],
    )
    .unwrap();
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    assert!(vm
        .invoke("Work", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: loop.unlimited"));
}

#[cfg(all(feature = "runtime", feature = "without-nsi"))]
#[test]
fn nsi_dispatch_is_excluded_from_the_runtime_build() {
    use nexa::vm::{Limits, Vm};
    let mut module = app();
    // Simulate a binary produced by an unrestricted compiler.
    module.execution.disabled_features.clear();
    set_main(
        &mut module,
        vec![
            Op::Const(Value::Int(1)),
            Op::CallNSI(contract()),
            Op::Return,
        ],
    );
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert!(vm
        .invoke("Main", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: nsi"));
}

#[cfg(feature = "runtime")]
#[test]
fn library_availability_checks_the_actual_function_frame() {
    use nexa::vm::{Limits, Vm};
    use nexa_compiler::compiler;
    let registry = Registry::default();
    let library = compiler::compile_named_for_language(&["export fn Work() {\n\tint value = 42;\n\tvalue = value + 1;\n}\nexport fn Other() {}\n"], true,
        Some("demo/feature"), &[], &registry, Language::PlusPlus).unwrap();
    let libs = vec![("demo/feature".into(), binary::encode(&library).unwrap())];
    let source = r#"@use demo "demo/feature"
fn Main() {}
export fn Available() bool {
	return vm_feature_available("demo/feature", "Work");
}
export fn Module() bool {
	return vm_feature_available("demo/feature");
}
export fn Work() {
	demo::Work();
}
"#;
    let module = compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &libs,
        &registry,
        Language::PlusPlus,
    )
    .unwrap();
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    vm.disable_features(&["int".into()]).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(vm.invoke("Module", &[]).unwrap(), Some(Value::Bool(true)));
    assert!(vm
        .invoke("Work", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: int"));
}

#[cfg(all(
    feature = "runtime",
    any(
        feature = "without-assembly",
        feature = "without-resources",
        feature = "without-viewnml",
        feature = "without-viewnxdart"
    )
))]
#[test]
fn source_feature_build_exclusions_reach_the_vm() {
    use nexa::vm::{Limits, Vm};
    for (name, mask) in [
        ("assembly", features::SOURCE_ASSEMBLY),
        ("resources", features::SOURCE_RESOURCES),
        ("viewnml", features::SOURCE_VIEWNML),
        ("viewnxdart", features::SOURCE_VIEWNXDART),
    ] {
        if !features::BUILD_DISABLED_CAPABILITIES.contains(&name) {
            continue;
        }
        let mut module = source_module("fn Main() {}\n", &Registry::default()).unwrap();
        // Simulate input from a compiler which has not excluded this feature.
        module.execution.disabled_features.clear();
        module.execution.source_features = Some(mask);
        let bytes = binary::encode(&module).unwrap();
        let mut vm = Vm::new_with_capabilities(
            Program::link(&bytes, &[]).unwrap(),
            Limits::default(),
            nexa::vm::HostCapabilities {
                trusted_source_metadata: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(vm
            .invoke("Main", &[])
            .unwrap_err()
            .contains(&format!("feature disabled by VM profile: {name}")));
        module.execution.source_features = Some(0);
        let bytes = binary::encode(&module).unwrap();
        let mut vm = Vm::new_with_capabilities(
            Program::link(&bytes, &[]).unwrap(),
            Limits::default(),
            nexa::vm::HostCapabilities {
                trusted_source_metadata: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
    }
}

#[cfg(all(
    feature = "runtime",
    any(
        feature = "without-loop-for",
        feature = "without-loop-conditional",
        feature = "without-loop-unlimited",
        feature = "without-loop-range"
    )
))]
#[test]
fn loop_feature_build_exclusions_reach_the_vm() {
    use nexa::execution::{LoopKind, LoopRegion};
    use nexa::vm::{Limits, Vm};
    for kind in [
        LoopKind::For,
        LoopKind::Conditional,
        LoopKind::Unlimited,
        LoopKind::Range,
    ] {
        let name = kind.feature();
        if !features::BUILD_DISABLED_CAPABILITIES.contains(&name) {
            continue;
        }
        let mut module = source_module("fn Main() {}\n", &Registry::default()).unwrap();
        module.execution.disabled_features.clear();
        let function = module
            .functions
            .iter()
            .find(|f| f.name == "Main")
            .unwrap()
            .id;
        set_main(
            &mut module,
            vec![
                Op::LoopEnter,
                Op::Const(Value::Bool(false)),
                Op::JumpFalse(4),
                Op::LoopBack(0),
                Op::Return,
            ],
        );
        module.execution.loop_regions = vec![LoopRegion {
            function,
            entry: 0,
            end: 4,
            kind,
        }];
        let bytes = binary::encode(&module).unwrap();
        let mut vm = Vm::new_with_capabilities(
            Program::link(&bytes, &[]).unwrap(),
            Limits::default(),
            nexa::vm::HostCapabilities {
                trusted_source_metadata: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(vm
            .invoke("Main", &[])
            .unwrap_err()
            .contains(&format!("feature disabled by VM profile: {name}")));
    }
}

#[cfg(all(
    feature = "runtime",
    not(any(
        feature = "without-loop-unlimited",
        feature = "without-loop-for",
        feature = "without-bool"
    ))
))]
#[test]
fn untrusted_binary_cannot_relabel_a_restricted_source_loop() {
    use nexa::vm::{Limits, Vm};
    let mut module = source_module(
        "fn Main() {}\nexport fn Work() {\n\tfor {\n\t\tbreak;\n\t}\n}\n",
        &Registry::default(),
    )
    .unwrap();
    module.execution.loop_regions[0].kind = nexa::execution::LoopKind::For;
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.disable_features(&["loop.unlimited".into()]).unwrap();
    assert!(vm
        .invoke("Work", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: loop.unlimited"));
    // Unrelated code remains callable: loop restrictions apply to loop regions.
    assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
}

#[cfg(all(
    feature = "runtime",
    not(feature = "backend-regex"),
    not(any(feature = "without-string", feature = "without-bool"))
))]
#[test]
fn omitted_standard_backend_is_not_available_in_vm_queries() {
    use nexa::vm::{Limits, Vm};
    let module = source_module("fn Main() {}\nexport fn Available() bool {\n\treturn vm_feature_available(\"std/regex\", \"Validate\");\n}\n", &Registry::default()).unwrap();
    let mut vm = Vm::new(
        Program::link(&binary::encode(&module).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
}
