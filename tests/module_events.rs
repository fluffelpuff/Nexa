//! Module-local events use the existing transactional scheduler.
use nexa::{
    binary, contracts,
    linker::Program,
    verifier,
    vm::{Execution, Limits, Vm},
    Id, Language, Module, Type, Value,
};
use nexa_compiler::compiler;

fn compile(source: &str) -> nexa::Result<Module> {
    compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
}

fn vm(source: &str) -> Vm {
    let module = compile(source).unwrap();
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap()
}

#[test]
fn typed_events_queue_multiple_handlers_in_source_order() {
    let mut vm = vm(r#"state int seen = 0;
event Unhandled(string data);
event Updated(int value);
onevent Updated(int value) {
	seen = seen * 10 + value;
}
async fn Step(int value) int {
	return value + 1;
}
async onevent Updated(int value) {
	int next = await Step(value);
	seen = seen * 10 + next;
}
onevent Implicit() {
	seen = seen * 10 + 5;
}
fn Main() {
	emit Unhandled("ignored");
	emit Updated(3);
	emit Implicit();
}
export fn Read() int {
	return seen;
}
"#);
    assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(3)));
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(34)));
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(345)));
    assert_eq!(vm.poll().unwrap(), None);
}

#[test]
fn emitted_events_are_discarded_on_failed_turn() {
    let mut vm = vm(r#"state int seen = 0;
onevent Changed(int value) {
	seen = value;
}
fn Main() {}
export fn Fail(int divisor) {
	emit Changed(42);
	int result = 1 / divisor;
}
export fn Read() int {
	return seen;
}
"#);
    assert!(vm.invoke("Fail", &[Value::Int(0)]).is_err());
    assert_eq!(vm.poll().unwrap(), None);
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
}

#[test]
fn invalid_module_event_source_is_rejected() {
    for source in [
        "event Changed(int value);\nevent Changed(int value);\nfn Main() {}\n",
        "event Changed(int value);\nonevent Changed(string value) {}\nfn Main() {}\n",
        "event Changed(int value);\nfn Main() {\n\temit Changed(\"wrong\");\n}\n",
        "event Changed(int value);\nfn Main() {\n\temit Changed();\n}\n",
        "fn Main() {\n\temit Unknown();\n}\n",
        "event Main();\nfn Main() {}\n",
    ] {
        assert!(
            compile(source).is_err(),
            "accepted invalid event source: {source}"
        );
    }
}

#[test]
fn forged_event_metadata_is_rejected_independently() {
    let module =
        compile("onevent Changed(int value) {}\nfn Main() {\n\temit Changed(42);\n}\n").unwrap();
    let mut forged = module.clone();
    forged.execution.events[0].handlers[0] = Id::symbol("function", "Main");
    assert!(verifier::verify(&forged).is_err());
    let mut forged = module.clone();
    forged.execution.events[0].args[0] = Type::Bool;
    assert!(verifier::verify(&forged).is_err());
    let mut forged = module.clone();
    let handler = forged.execution.events[0].handlers[0];
    forged.execution.events[0].handlers.push(handler);
    assert!(verifier::verify(&forged).is_err());
    let mut forged = module;
    forged.execution.events.clear();
    assert!(verifier::verify(&forged).is_err());
}

#[test]
fn library_local_event_uses_its_own_module() {
    let source = r#"state int seen = 0;
onevent Changed(int value) {
	seen = value;
}
export fn Send(int value) {
	emit Changed(value);
}
export fn Read() int {
	return seen;
}
"#;
    let library = compiler::compile_named_for_language(
        &[source],
        true,
        Some("demo/events"),
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap();
    let libraries = vec![("demo/events".into(), binary::encode(&library).unwrap())];
    let app = compiler::compile_named_for_language(
        &[r#"@use events "demo/events"
fn Main() {
	events::Send(42);
}
export fn Read() int {
	return events::Read();
}
"#],
        false,
        None,
        &libraries,
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap();
    let bytes = binary::encode(&app).unwrap();
    let mut vm = Vm::new(
        Program::link(&bytes, &libraries).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(vm.invoke("Main", &[]).unwrap(), None);
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
}

#[test]
fn exported_events_link_and_dispatch_to_local_and_imported_handlers() {
    let source = r#"state int seen = 0;
export event Notice(int value);
export onevent Changed(int value) {
	seen = value;
}
event Hidden(int value);
export fn Send(int value) {
	emit Changed(value);
}
export fn Read() int {
	return seen;
}
"#;
    let registry = contracts::Registry::default();
    let library = compiler::compile_named_for_language(
        &[source],
        true,
        Some("demo/events"),
        &[],
        &registry,
        Language::PlusPlus,
    )
    .unwrap();
    let libs = vec![("demo/events".into(), binary::encode(&library).unwrap())];
    let source = r#"@use events "demo/events"
state int seen = 0;
onevent events::Changed(int value) {
	seen = events::Read() + value;
}
onevent events::Notice(int value) {
	seen = seen + value;
}
fn Main() {
	events::Send(42);
	emit events::Notice(7);
}
export fn Read() int {
	return seen;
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
    assert_eq!(binary::decode(&bytes).unwrap(), app);
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(84)));
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(91)));
    assert_eq!(vm.poll().unwrap(), None);

    let private =
        "@use events \"demo/events\"\nonevent events::Hidden(int value) {}\nfn Main() {}\n";
    assert!(compiler::compile_named_for_language(
        &[private],
        false,
        None,
        &libs,
        &registry,
        Language::PlusPlus
    )
    .is_err());
    let mut incompatible = library.clone();
    incompatible
        .execution
        .events
        .iter_mut()
        .find(|e| e.name == "Notice")
        .unwrap()
        .args[0] = Type::Bool;
    let changed = vec![("demo/events".into(), binary::encode(&incompatible).unwrap())];
    assert!(Program::link(&bytes, &changed).is_err());
    let mut hidden = library;
    hidden
        .execution
        .events
        .iter_mut()
        .find(|e| e.name == "Notice")
        .unwrap()
        .exported = false;
    let hidden = vec![("demo/events".into(), binary::encode(&hidden).unwrap())];
    assert!(Program::link(&bytes, &hidden).is_err());
}

#[test]
fn nxsharp_can_use_the_same_module_event_path() {
    let registry = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let source = r#"state int seen = 0;
onevent Changed(int value) {
	seen = value;
}
export fn Send() {
	emit Changed(42);
}
export fn Read() int {
	return seen;
}
component Main() {
	viewnml {
		<Text text="Test" />
	}
}
"#;
    let module = compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &[],
        &registry,
        Language::Sharp,
    )
    .unwrap();
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    vm.invoke("Send", &[]).unwrap();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
}

// Use the existing VM-level execution descriptors; the NX source frontend
// does not yet expose the protected virtual stack declaration syntax.
fn stack_event_fixture(source: &str, fuel: i64) -> Module {
    use nexa::{
        execution::{ContextMember, VStackDescriptor, Visibility},
        DescriptorRef, Op, ReferenceType, State, Storage, SymbolVersion,
    };
    let mut module = compile(source).unwrap();
    let entry = Id::symbol("function", "Work");
    let stack = Id::symbol("vstack", "Worker");
    module.execution.vstacks.push(VStackDescriptor {
        id: stack,
        name: "Worker".into(),
        version: SymbolVersion::INITIAL,
        entry,
        members: vec![ContextMember {
            target: entry,
            visibility: Visibility::Public,
        }],
    });
    let worker = module.states.len() as u16;
    let ty = Type::Reference(ReferenceType::VStack(DescriptorRef {
        module: None,
        name: "Worker".into(),
        version: SymbolVersion::INITIAL,
    }));
    module.states.push(State {
        name: "worker".into(),
        initial: Value::zero(ty),
        storage: Storage::State,
    });
    for function in &mut module.functions {
        function.code = match function.name.as_str() {
            "Main" => vec![
                Op::VStackCreate(stack),
                Op::StoreState(worker),
                Op::LoadState(worker),
                Op::Const(Value::Int(-1)),
                Op::Const(Value::Int(fuel)),
                Op::VStackSetBudget,
                Op::LoadState(worker),
                Op::VStackStart,
                Op::Return,
            ],
            "Status" => vec![Op::LoadState(worker), Op::VStackStatus, Op::Return],
            "Cancel" => vec![Op::LoadState(worker), Op::VStackCancel, Op::Return],
            "Join" => vec![Op::LoadState(worker), Op::VStackJoin, Op::Return],
            _ => continue,
        };
    }
    module
}

fn stack_event_vm(module: Module) -> Vm {
    let bytes = binary::encode(&module).unwrap();
    Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap()
}

#[test]
fn virtual_stack_events_run_in_separate_committed_turns_before_stack_completion() {
    let mut vm = stack_event_vm(stack_event_fixture(
        r#"state int seen = 0;
onevent Changed() {
	seen = seen * 10 + 2;
	emit Followup();
}
onevent Changed() {
	seen = seen * 10 + 3;
}
onevent Followup() {
	seen = seen * 10 + 4;
}
async fn Work() int {
	seen = 1;
	emit Changed();
	return 42;
}
fn Main() {}
export fn Status() int {
	return 0;
}
export async fn Join() int {
	return 0;
}
export fn Read() int {
	return seen;
}
"#,
        -1,
    ));
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(1)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(1)));
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(12)));
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(123)));
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(1234)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
    assert_eq!(vm.invoke("Join", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn virtual_stack_event_runs_before_yielded_continuation_and_keeps_fifo() {
    let mut vm = stack_event_vm(stack_event_fixture(
        r#"state int seen = 0;
onevent Changed() {
	seen = seen * 10 + 2;
}
onevent Root() {
	seen = seen * 10 + 3;
}
async fn Work() {
	seen = 1;
	emit Changed();
	#opcodel VStackYield
	seen = seen * 10 + 4;
}
fn Main() {}
export fn RootWork() {
	emit Root();
}
export fn Read() int {
	return seen;
}
"#,
        -1,
    ));
    vm.invoke("Main", &[]).unwrap();
    vm.poll().unwrap().unwrap(); // commit the yield and pending Changed
    vm.invoke("RootWork", &[]).unwrap(); // queued after the stack's ready ticket
    vm.poll().unwrap().unwrap(); // Changed is dispatched in the same stack
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(12)));
    vm.poll().unwrap().unwrap(); // older root job precedes the next stack turn
    vm.poll().unwrap().unwrap(); // resume the entry
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(1234)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn asynchronous_event_handler_can_yield_without_leaving_its_stack() {
    let mut vm = stack_event_vm(stack_event_fixture(
        r#"state int seen = 0;
async onevent Changed() {
	seen = 1;
	#opcodel VStackYield
	seen = 2;
}
onevent Changed() {
	seen = 3;
}
async fn Work() {
	emit Changed();
}
fn Main() {}
export fn Status() int {
	return 0;
}
export fn Read() int {
	return seen;
}
"#,
        -1,
    ));
    vm.invoke("Main", &[]).unwrap();
    vm.poll().unwrap().unwrap(); // entry emits and commits
    vm.poll().unwrap().unwrap(); // first handler yields
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(1)));
    vm.poll().unwrap().unwrap(); // first handler resumes and commits
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(2)));
    vm.poll().unwrap().unwrap(); // next handler runs in the same stack
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(3)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn virtual_stack_event_keeps_own_security_context() {
    let mut vm = stack_event_vm(stack_event_fixture(
        r#"state int seen = 0;
onevent Changed() {
	seen = seen + 1;
}
async fn Work() {
	#opcodel RestrictOpcode Add, TRAP
	emit Changed();
}
fn Main() {}
export fn Status() int {
	return 0;
}
export fn Read() int {
	return seen + 1;
}
"#,
        -1,
    ));
    vm.invoke("Main", &[]).unwrap();
    vm.poll().unwrap().unwrap();
    assert!(vm.poll().unwrap_err().contains("restricted opcode"));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(6)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(1)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn virtual_stack_event_uses_remaining_lifetime_fuel() {
    let mut vm = stack_event_vm(stack_event_fixture(
        r#"state int seen = 0;
onevent Changed() {
	seen = 42;
}
async fn Work() {
	emit Changed();
}
fn Main() {}
export fn Status() int {
	return 0;
}
export fn Read() int {
	return seen;
}
"#,
        2,
    )); // exactly Emit + Return, not enough for the handler
    vm.invoke("Main", &[]).unwrap();
    vm.poll().unwrap().unwrap();
    assert!(vm
        .poll()
        .unwrap_err()
        .contains("virtual stack instruction budget exhausted"));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(6)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn cancelled_virtual_stack_drops_committed_events_without_root_delivery() {
    let mut vm = stack_event_vm(stack_event_fixture(
        r#"state int seen = 0;
onevent Changed() {
	seen = 42;
}
async fn Work() {
	emit Changed();
}
fn Main() {}
export fn Cancel() {}
export fn Status() int {
	return 0;
}
export fn Read() int {
	return seen;
}
"#,
        -1,
    ));
    vm.invoke("Main", &[]).unwrap();
    vm.poll().unwrap().unwrap();
    vm.invoke("Cancel", &[]).unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(7)));
    assert!(vm.poll().unwrap().is_none());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
}

#[test]
fn failed_virtual_stack_turn_does_not_publish_events() {
    let mut vm = stack_event_vm(stack_event_fixture(
        r#"state int seen = 0;
onevent Changed() {
	seen = 42;
}
async fn Work() {
	emit Changed();
	int divisor = seen;
	int ignored = 1 / divisor;
}
fn Main() {}
export fn Status() int {
	return 0;
}
export fn Read() int {
	return seen;
}
"#,
        -1,
    ));
    vm.invoke("Main", &[]).unwrap();
    assert!(vm.poll().is_err());
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(6)));
    assert!(vm.poll().unwrap().is_none());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
}

#[test]
fn existing_emit_opcode_restriction_applies_to_module_events() {
    let mut vm = vm(r#"onevent Changed() {}
fn Main() {
	#opcodel RestrictOpcode Emit, TRAP
	emit Changed();
}
"#);
    assert!(vm
        .invoke("Main", &[])
        .unwrap_err()
        .contains("restricted opcode"));
    assert!(vm.poll().unwrap().is_none());
}
