//! Native RuntimeHost integration against a real VM and the existing adapter.
// VMScript is not part of Beta 2; run with `--features vmscript`.
#![cfg(feature = "vmscript")]
#![cfg(all(
    any(unix, windows),
    not(target_arch = "wasm32"),
    not(any(
        feature = "without-reference",
        feature = "without-async",
        feature = "without-await",
        feature = "without-int"
    ))
))]
use nexa_vm::{
    binary,
    bridge::{Configuration, Contract, Dispatch},
    contracts::Registry,
    execution::{ContextMember, VStackDescriptor, Visibility},
    linker::Program,
    runtime_host::RuntimeHost,
    runtime_manager::{Entry, RuntimeSpec},
    vm::{Execution, HostRequest, Limits, Vm},
    DescriptorRef, Function, HostFunction, Id, Language, Module, Op, ReferenceType, Signature,
    State, Storage, SymbolVersion, Type, Value,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

static NEXT: AtomicU64 = AtomicU64::new(1);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "nexa-runtime-host-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn python(&self, source: &str) -> RuntimeSpec {
        let module = self.0.join("foreign.py");
        fs::write(&module, source).unwrap();
        let adapter =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/bridge/adapters/python.py");
        RuntimeSpec {
            executable: None,
            entry: Entry::Python { adapter, module },
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn id(name: &str) -> Id {
    Id::symbol("fn", name)
}
fn block() -> Id {
    Id::symbol("test-foreign-block", "Counter")
}
fn int_signature() -> Signature {
    Signature {
        args: vec![],
        result: Some(Type::Int),
    }
}
fn fixture_vm() -> (Vm, Configuration) {
    let next = HostFunction {
        id: nexa_vm::contracts::function_id("demo", "Next"),
        alias: "demo".into(),
        name: "Next".into(),
        signature: int_signature(),
    };
    let next_async = HostFunction {
        id: nexa_vm::contracts::function_id("demo", "NextAsync"),
        alias: "demo".into(),
        name: "NextAsync".into(),
        signature: int_signature(),
    };
    let mut registry = Registry::default();
    registry.register_function(next.clone()).unwrap();
    registry.register_function(next_async.clone()).unwrap();
    let worker = Id::symbol("vstack", "Worker");
    let function = |name: &str, exported, asynchronous, result, code| Function {
        id: id(name),
        name: name.into(),
        exported,
        asynchronous,
        owner: None,
        signature: Signature {
            args: vec![],
            result,
        },
        locals: vec![],
        code,
    };
    let module = Module {
        language: Language::PlusPlus,
        library: false,
        jit: false,
        identity: None,
        library_version: None,
        dependency_versions: Default::default(),
        dependencies: vec![],
        function_exports: vec![],
        type_exports: vec![],
        type_imports: vec![],
        imports: vec![],
        ui: None,
        hosts: vec![next.clone(), next_async.clone()],
        execution: nexa_vm::execution::ExecutionDescriptors {
            vstacks: vec![VStackDescriptor {
                id: worker,
                name: "Worker".into(),
                version: SymbolVersion::INITIAL,
                entry: id("Entry"),
                members: vec![ContextMember {
                    target: id("Entry"),
                    visibility: Visibility::Public,
                }],
            }],
            ..Default::default()
        },
        states: vec![State {
            name: "worker".into(),
            initial: Value::zero(Type::Reference(ReferenceType::VStack(DescriptorRef {
                module: None,
                name: "Worker".into(),
                version: SymbolVersion::INITIAL,
            }))),
            storage: Storage::State,
        }],
        functions: vec![
            function("Main", true, false, None, vec![Op::Return]),
            function(
                "Root",
                true,
                false,
                Some(Type::Int),
                vec![Op::CallHost(next.id), Op::Return],
            ),
            function(
                "Bump",
                false,
                false,
                Some(Type::Int),
                vec![Op::Const(Value::Int(7)), Op::Return],
            ),
            function(
                "Entry",
                false,
                true,
                Some(Type::Int),
                vec![Op::AwaitHost(next_async.id), Op::Return],
            ),
            function(
                "Spawn",
                true,
                false,
                None,
                vec![
                    Op::VStackCreate(worker),
                    Op::StoreState(0),
                    Op::LoadState(0),
                    Op::VStackStart,
                    Op::Return,
                ],
            ),
            function(
                "Join",
                true,
                true,
                Some(Type::Int),
                vec![Op::LoadState(0), Op::VStackJoin, Op::Return],
            ),
            function(
                "Cancel",
                true,
                false,
                None,
                vec![Op::LoadState(0), Op::VStackCancel, Op::Return],
            ),
            function(
                "CancelThenCall",
                true,
                false,
                Some(Type::Int),
                vec![
                    Op::LoadState(0),
                    Op::VStackCancel,
                    Op::CallHost(next.id),
                    Op::Return,
                ],
            ),
        ],
    };
    let config = Configuration {
        functions: vec![
            Contract {
                id: next.id,
                name: next.name,
                asynchronous: false,
                signature: next.signature,
            },
            Contract {
                id: next_async.id,
                name: next_async.name,
                asynchronous: true,
                signature: next_async.signature,
            },
        ],
        callbacks: vec![Contract {
            id: id("Bump"),
            name: "Bump".into(),
            asynchronous: false,
            signature: int_signature(),
        }],
    };
    let vm = Vm::new(
        Program::link_with_registry(
            &binary::nxbf::encode_module(&module).unwrap(),
            &[],
            &registry,
        )
        .unwrap(),
        Limits::default(),
    )
    .unwrap();
    (vm, config)
}
fn request(execution: Execution) -> HostRequest {
    let Execution::AwaitingHost(request) = execution else {
        panic!("expected host request")
    };
    request
}
fn host(vm: &mut Vm) -> RuntimeHost<'_> {
    RuntimeHost::new(vm, Duration::from_secs(5), Duration::from_millis(200)).unwrap()
}
fn has_fault(events: &[Dispatch]) -> bool {
    events.iter().any(|e| matches!(e, Dispatch::Fault(..)))
}

#[test]
fn stack_identity_comes_from_vm_and_provisional_cancel_is_not_terminal() {
    let (mut vm, _) = fixture_vm();
    let root = request(vm.start(id("Root"), &[]).unwrap());
    assert_eq!(vm.runtime_request_context(&root).unwrap().0, 0);
    vm.reject(root.sequence).unwrap();
    vm.invoke("Spawn", &[]).unwrap();
    let child = request(vm.poll().unwrap().unwrap());
    let stack = vm.runtime_request_context(&child).unwrap().0;
    assert_ne!(stack, 0);
    assert!(!vm.runtime_stack_ended(stack));
    let mut forged = child.clone();
    forged.sequence += 100;
    assert!(vm.runtime_request_context(&forged).is_err());
    let exclusive = request(vm.start(id("CancelThenCall"), &[]).unwrap());
    assert!(!vm.runtime_stack_ended(stack));
    vm.reject(exclusive.sequence).unwrap();
    assert!(!vm.runtime_stack_ended(stack));
    vm.invoke("Cancel", &[]).unwrap();
    assert!(vm.runtime_stack_ended(stack));
    assert!(!vm.runtime_stack_ended(0));
}

#[test]
#[ignore = "requires Python"]
fn lazy_handshake_reuse_callback_and_stack_completion() {
    let (mut vm, config) = fixture_vm();
    let fixture = Fixture::new();
    let spec = fixture.python("count = 0\ndef Next():\n global count\n count += 1\n return count + nexa.Bump()\nasync def NextAsync():\n global count\n count += 1\n return count\n");
    let mut host = host(&mut vm);
    assert!(host.sessions().is_empty());
    let mut root_session = 0;
    for expected in [8, 9] {
        let req = request(host.vm_mut().start(id("Root"), &[]).unwrap());
        let (session, events) = host.begin(block(), &spec, &config, &req).unwrap();
        assert!(events.is_empty(), "{events:?}");
        if root_session == 0 {
            root_session = session;
        } else {
            assert_eq!(session, root_session);
        }
        assert!(host.receive(session).unwrap().is_empty()); // callback reply was sent
        assert_eq!(
            host.receive(session).unwrap(),
            vec![Dispatch::Execution(Execution::Completed(Some(Value::Int(
                expected
            ))))]
        );
    }
    host.vm_mut().invoke("Spawn", &[]).unwrap();
    let events = host.poll().unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(req))] = events.as_slice() else {
        panic!("{events:?}")
    };
    let (child_session, events) = host.begin(block(), &spec, &config, req).unwrap();
    assert!(events.is_empty(), "{events:?}");
    assert_ne!(child_session, root_session);
    let events = host.receive(child_session).unwrap();
    assert!(!has_fault(&events), "{events:?}");
    // A completed V-Stack publishes its result for joins, not as the
    // ordinary scheduler outcome (which deliberately suppresses it).
    assert!(events.contains(&Dispatch::Execution(Execution::Completed(None))));
    assert!(events.contains(&Dispatch::Closed(child_session)));
    assert_eq!(
        host.vm_mut().start(id("Join"), &[]).unwrap(),
        Execution::Completed(Some(Value::Int(1)))
    );
    assert_eq!(host.sessions(), vec![root_session]);
    assert_eq!(host.close_all(), vec![Dispatch::Closed(root_session)]);
    assert!(host.sessions().is_empty());
}

#[test]
#[ignore = "requires Python"]
fn process_failure_disconnects_and_cancels_the_vm_request() {
    let (mut vm, config) = fixture_vm();
    let fixture = Fixture::new();
    let spec =
        fixture.python("import os\ndef Next(): os._exit(7)\nasync def NextAsync(): return 1\n");
    let mut host = host(&mut vm);
    let req = request(host.vm_mut().start(id("Root"), &[]).unwrap());
    let (session, events) = host.begin(block(), &spec, &config, &req).unwrap();
    assert!(events.is_empty(), "{events:?}");
    let events = host.receive(session).unwrap();
    assert!(has_fault(&events), "{events:?}");
    assert!(host.sessions().is_empty());
    assert!(host.vm().pending_requests().is_empty());
    assert!(host.begin(block(), &spec, &config, &req).is_err());
}

#[test]
#[ignore = "requires Python"]
fn deferred_reply_is_retried_without_reading_another_frame() {
    let (mut vm, config) = fixture_vm();
    let fixture = Fixture::new();
    let spec = fixture.python("def Next(): return 10\nasync def NextAsync(): return 21\n");
    let mut host = host(&mut vm);
    host.vm_mut().invoke("Spawn", &[]).unwrap();
    let events = host.poll().unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(req))] = events.as_slice() else {
        panic!("{events:?}")
    };
    let (session, events) = host.begin(block(), &spec, &config, req).unwrap();
    assert!(events.is_empty(), "{events:?}");
    let exclusive = request(host.vm_mut().start(id("Root"), &[]).unwrap());
    let events = host.receive(session).unwrap();
    assert!(matches!(events.as_slice(), [Dispatch::Deferred(id, _)] if *id == session));
    assert_eq!(host.sessions(), vec![session]);
    host.vm_mut().reject(exclusive.sequence).unwrap();
    assert!(host.reconcile().is_empty());
    let events = host.receive(session).unwrap();
    assert!(!has_fault(&events), "{events:?}");
    assert!(events.contains(&Dispatch::Closed(session)));
    assert_eq!(
        host.vm_mut().start(id("Join"), &[]).unwrap(),
        Execution::Completed(Some(Value::Int(21)))
    );
    assert!(host.sessions().is_empty());
}

#[test]
#[ignore = "requires Python"]
fn committed_stack_cancel_closes_only_its_runtime() {
    let (mut vm, config) = fixture_vm();
    let fixture = Fixture::new();
    let spec = fixture.python("def Next(): return 10\nasync def NextAsync(): return 21\n");
    let mut host = host(&mut vm);
    let root = request(host.vm_mut().start(id("Root"), &[]).unwrap());
    let (root_session, events) = host.begin(block(), &spec, &config, &root).unwrap();
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(
        host.receive(root_session).unwrap(),
        vec![Dispatch::Execution(Execution::Completed(Some(Value::Int(
            10
        ))))]
    );
    host.vm_mut().invoke("Spawn", &[]).unwrap();
    let events = host.poll().unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(req))] = events.as_slice() else {
        panic!("{events:?}")
    };
    let (child_session, events) = host.begin(block(), &spec, &config, req).unwrap();
    assert!(events.is_empty(), "{events:?}");
    let exclusive = request(host.vm_mut().start(id("CancelThenCall"), &[]).unwrap());
    assert!(host.reconcile().is_empty());
    assert_eq!(host.sessions().len(), 2);
    host.vm_mut().reject(exclusive.sequence).unwrap();
    assert!(host.reconcile().is_empty());
    assert_eq!(host.sessions().len(), 2);
    host.vm_mut().invoke("Cancel", &[]).unwrap();
    let events = host.reconcile();
    assert!(
        events.contains(&Dispatch::Closed(child_session)),
        "{events:?}"
    );
    assert_eq!(host.sessions(), vec![root_session]);
    assert!(host.vm().pending_requests().is_empty());
    let root = request(host.vm_mut().start(id("Root"), &[]).unwrap());
    let (again, events) = host.begin(block(), &spec, &config, &root).unwrap();
    assert_eq!(again, root_session);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(
        host.receive(root_session).unwrap(),
        vec![Dispatch::Execution(Execution::Completed(Some(Value::Int(
            10
        ))))]
    );
}
