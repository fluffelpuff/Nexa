//! NXBC declaration round trips and fail-closed validation.
use nexa::vm::{Limits, Vm};
use nexa::{
    binary, execution::*, verifier, DescriptorRef, Id, Module, Op, ReferenceType, Signature,
    SymbolVersion, Type, Value,
};
use std::sync::Arc;
mod common;
use common::{compiler, Program};

fn reference(name: &str, stack: bool) -> Type {
    let id = DescriptorRef {
        module: None,
        name: name.into(),
        version: SymbolVersion::INITIAL,
    };
    Type::Reference(if stack {
        ReferenceType::VStack(id)
    } else {
        ReferenceType::Context(id)
    })
}

fn fixture() -> Module {
    let mut m = compiler::compile(
        &["fn Member() {}\nfn Entry() {}\nexport fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let member = m.functions.iter().find(|f| f.name == "Member").unwrap().id;
    let entry = m.functions.iter().find(|f| f.name == "Entry").unwrap().id;
    let f = m.functions.iter_mut().find(|f| f.id == member).unwrap();
    let receiver = reference("Counter", false);
    f.signature.args.insert(0, receiver.clone());
    f.locals.insert(0, receiver);
    m.execution.contexts.push(ContextDescriptor {
        id: Id::symbol("context", "Counter"),
        name: "Counter".into(),
        version: SymbolVersion::INITIAL,
        slots: vec![ContextSlot {
            name: "value".into(),
            ty: Type::Int,
            read: Visibility::Private,
            write: Visibility::Private,
        }],
        members: vec![ContextMember {
            target: member,
            visibility: Visibility::Public,
        }],
    });
    m.execution.vstacks.push(VStackDescriptor {
        id: Id::symbol("vstack", "Worker"),
        name: "Worker".into(),
        version: SymbolVersion::INITIAL,
        entry,
        members: vec![ContextMember {
            target: entry,
            visibility: Visibility::Public,
        }],
    });
    m
}

#[test]
fn execution_roundtrip_and_section_bounds() {
    let m = fixture();
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    let (start, len) = common::section_offset(&bytes, binary::nxbf::EXEC);
    let payload = &bytes[start..start + len];
    let mut extra = payload.to_vec();
    extra.push(0);
    for wrong in [&[][..], &payload[..len - 1], extra.as_slice()] {
        assert!(
            binary::decode(&common::replace_section(&bytes, binary::nxbf::EXEC, wrong)).is_err()
        );
    }
    let mut bad = bytes.clone();
    // First slot visibility follows descriptor count/id/name and slot count/name/type.
    assert_eq!(bytes[start + 2], 0x0b); // fixture's descriptor ID uses UINT8 index
    let visibility = start + 2 + 2 + 2 + "Counter".len() + 16 + 2 + 2 + "value".len() + 1;
    bad[visibility] = 2;
    assert!(binary::decode(&bad).is_err());
    // Descriptors alone grant no execution authority. Merely declaring a
    // virtual stack no longer prevents ordinary program execution.
    let program = Program::link(&bytes, &[]).unwrap();
    let mut vm = Vm::new(program, Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.start(m.execution.vstacks[0].entry, &[]).is_err());
}

#[test]
fn execution_invalid_metadata_rejected() {
    let m = fixture();
    let mut bad = m.clone();
    bad.execution.vstacks[0].id = bad.execution.contexts[0].id;
    assert!(verifier::verify(&bad).is_err());
    let mut bad = m.clone();
    bad.execution.contexts[0]
        .slots
        .push(m.execution.contexts[0].slots[0].clone());
    assert!(verifier::verify(&bad).is_err());
    let mut bad = m.clone();
    bad.execution.contexts[0].members[0].target = Id::new(1).unwrap();
    assert!(verifier::verify(&bad).is_err());
    let mut bad = m.clone();
    bad.execution.vstacks[0].members[0].visibility = Visibility::Private;
    assert!(verifier::verify(&bad).is_err());
    let mut bad = m.clone();
    bad.execution.contexts[0].members[0].target = m
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    assert!(verifier::verify(&bad).is_err());
    let mut bad = m;
    bad.execution.contexts[0]
        .members
        .push(bad.execution.vstacks[0].members[0].clone());
    assert!(verifier::verify(&bad).is_err());
}

#[test]
fn existing_modules_use_empty_execution_section() {
    let mut m = fixture();
    m.execution = ExecutionDescriptors::default();
    let member = m.functions.iter_mut().find(|f| f.name == "Member").unwrap();
    member.signature.args.clear();
    member.locals.clear();
    let bytes = binary::encode(&m).unwrap();
    let program = Program::link(&bytes, &[]).unwrap();
    let mut vm = Vm::new(program, Limits::default()).unwrap();
    assert_eq!(
        vm.invoke("Evaluate", &[]).unwrap(),
        Some(nexa::Value::Int(42))
    );
}

#[test]
fn execution_opcodes_reject_invalid_operands_and_targets() {
    let mut m = fixture();
    let id = m.execution.contexts[0].id;
    let ops = [
        Op::ContextCreate(id),
        Op::ContextLoad(0),
        Op::ContextStore(0),
        Op::RefEqual,
        Op::FunctionRef(id),
        Op::FunctionRefImport(id),
        Op::ContextFunctionRef(id),
        Op::CallIndirect,
        Op::AwaitIndirect,
        Op::CallContext(id),
        Op::AwaitContext(id),
        Op::VStackCreate(id),
        Op::VStackSetBudget,
        Op::VStackStart,
        Op::VStackStatus,
        Op::VStackCancel,
        Op::VStackYield,
        Op::VStackSuspend,
        Op::VStackResume,
        Op::VStackJoin,
        Op::VStackFunctionRef(id),
    ];
    let index = m
        .functions
        .iter()
        .position(|f| f.name == "Evaluate")
        .unwrap();
    for op in ops {
        m.functions[index].code.insert(0, op);
        assert!(
            verifier::verify(&m).is_err(),
            "invalid opcode operands: {:?}",
            m.functions[index].code[0]
        );
        assert!(binary::encode(&m).is_err());
        m.functions[index].code.remove(0);
    }
}

#[test]
fn protected_members_cannot_be_called_from_unbound_scopes() {
    let mut m = fixture();
    let member = m.execution.contexts[0].members[0].target;
    let index = m
        .functions
        .iter()
        .position(|f| f.name == "Evaluate")
        .unwrap();
    for op in [Op::Call(member), Op::DeferCall(member)] {
        m.functions[index].code.insert(0, op);
        assert!(verifier::verify(&m)
            .unwrap_err()
            .contains("unbound execution member call"));
        m.functions[index].code.remove(0);
    }
    let entry = m.execution.vstacks[0].entry;
    let index = m.functions.iter().position(|f| f.id == entry).unwrap();
    m.functions[index].code.insert(0, Op::Call(member));
    assert!(verifier::verify(&m)
        .unwrap_err()
        .contains("unbound execution member call"));
}

#[test]
fn protected_members_cannot_be_ui_lifecycle_callbacks() {
    let mut m = fixture();
    let member = m.execution.contexts[0].members[0].target;
    m.ui.as_mut().unwrap().hooks[0] = Some(member);
    assert!(verifier::verify(&m)
        .unwrap_err()
        .contains("execution member cannot be a UI callback"));
}

#[test]
fn local_context_types_and_stack_effects() {
    let mut m = fixture();
    let descriptor = m.execution.contexts[0].id;
    let member = m.execution.contexts[0].members[0].target;
    let ty = reference("Counter", false);
    m.execution.contexts[0].slots[0].read = Visibility::Public;
    m.execution.contexts[0].slots[0].write = Visibility::Public;
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.locals.push(ty.clone());
    let slot = (f.locals.len() - 1) as u64;
    f.code = vec![
        Op::Const(Value::Int(1)),
        Op::ContextCreate(descriptor),
        Op::StoreLocal(slot),
        Op::LoadLocal(slot),
        Op::LoadLocal(slot),
        Op::RefEqual,
        Op::Pop,
        Op::LoadLocal(slot),
        Op::ContextFunctionRef(member),
        Op::CallIndirect,
        Op::LoadLocal(slot),
        Op::CallContext(member),
        Op::LoadLocal(slot),
        Op::Const(Value::Int(42)),
        Op::ContextStore(0),
        Op::LoadLocal(slot),
        Op::ContextLoad(0),
        Op::Return,
    ];
    assert!(verifier::verify(&m).is_ok());
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    let mut bad = m.clone();
    bad.execution.contexts[0].slots[0].read = Visibility::Private;
    assert!(verifier::verify(&bad)
        .unwrap_err()
        .contains("private context slot read"));
    let mut bad = m.clone();
    bad.execution.contexts[0].slots[0].write = Visibility::Private;
    assert!(verifier::verify(&bad)
        .unwrap_err()
        .contains("private context slot write"));
    let mut bad = m;
    bad.execution.contexts[0].members[0].visibility = Visibility::Private;
    assert!(verifier::verify(&bad)
        .unwrap_err()
        .contains("private execution member access"));
}

#[test]
fn virtual_stack_control_stack_effects() {
    let mut m = fixture();
    let descriptor = m.execution.vstacks[0].id;
    let entry = m.execution.vstacks[0].entry;
    let worker = m.functions.iter_mut().find(|f| f.id == entry).unwrap();
    worker.asynchronous = true;
    worker.code = vec![Op::VStackYield, Op::Return];
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.asynchronous = true;
    f.locals.push(reference("Worker", true));
    let slot = (f.locals.len() - 1) as u64;
    f.code = vec![
        Op::VStackCreate(descriptor),
        Op::StoreLocal(slot),
        Op::LoadLocal(slot),
        Op::Const(Value::Int(-1)),
        Op::Const(Value::Int(-1)),
        Op::VStackSetBudget,
        Op::LoadLocal(slot),
        Op::VStackStart,
        Op::LoadLocal(slot),
        Op::VStackStatus,
        Op::Pop,
        Op::LoadLocal(slot),
        Op::VStackSuspend,
        Op::LoadLocal(slot),
        Op::VStackResume,
        Op::LoadLocal(slot),
        Op::VStackJoin,
        Op::LoadLocal(slot),
        Op::VStackCancel,
        Op::Const(Value::Int(42)),
        Op::Return,
    ];
    assert!(verifier::verify(&m).is_ok());
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    let entry = m
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    assert_eq!(
        vm.start(entry, &[]).unwrap(),
        nexa::vm::Execution::AwaitingStack
    );
    assert_eq!(
        vm.poll().unwrap(),
        Some(nexa::vm::Execution::Completed(None))
    ); // yield
    assert_eq!(
        vm.poll().unwrap(),
        Some(nexa::vm::Execution::Completed(None))
    ); // worker return
    assert_eq!(
        vm.poll().unwrap(),
        Some(nexa::vm::Execution::Completed(Some(Value::Int(42))))
    );
    assert!(vm.poll().unwrap().is_none());
    let mut bad = m;
    bad.functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .asynchronous = false;
    assert!(verifier::verify(&bad)
        .unwrap_err()
        .contains("join requires async"));
}

#[test]
fn callable_without_descriptors_can_execute() {
    let mut m = fixture();
    m.execution = ExecutionDescriptors::default();
    let member = m.functions.iter_mut().find(|f| f.name == "Member").unwrap();
    member.signature.args.clear();
    member.locals.clear();
    let target = m.functions.iter().find(|f| f.name == "Entry").unwrap().id;
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code = vec![
        Op::FunctionRef(target),
        Op::CallIndirect,
        Op::Const(Value::Int(42)),
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

#[test]
fn reference_types_reject_unresolved_identity_and_persistence() {
    let mut m = fixture();
    let ty = Type::Optional(Arc::new(reference("Counter", false)));
    m.execution.contexts[0].slots.push(ContextSlot {
        name: "next".into(),
        ty: ty.clone(),
        read: Visibility::Private,
        write: Visibility::Private,
    });
    assert_eq!(binary::decode(&binary::encode(&m).unwrap()).unwrap(), m);
    let mut bad = m.clone();
    bad.execution.contexts[0].slots[1].ty = reference("Unknown", false);
    assert!(verifier::verify(&bad)
        .unwrap_err()
        .contains("unresolved execution descriptor"));
    let mut bad = m.clone();
    bad.execution.contexts[0].slots[1].ty = reference("Worker", false);
    assert!(verifier::verify(&bad).is_err());
    let mut bad = m.clone();
    bad.execution.contexts[0].slots[1].ty =
        Type::Reference(ReferenceType::Context(DescriptorRef {
            module: Some("demo/other".into()),
            name: "Counter".into(),
            version: SymbolVersion::INITIAL,
        }));
    assert!(verifier::verify(&bad).is_err());
    let mut bad = m;
    bad.states.push(nexa::State {
        name: "saved".into(),
        initial: Value::zero(ty),
        storage: nexa::Storage::Persist,
    });
    assert!(verifier::verify(&bad)
        .unwrap_err()
        .contains("cannot be stored or persisted"));
}

#[test]
fn async_bound_and_stack_member_callable_verification() {
    let mut m = fixture();
    let descriptor = m.execution.contexts[0].id;
    let member = m.execution.contexts[0].members[0].target;
    let worker = m.execution.vstacks[0].id;
    let entry = m.execution.vstacks[0].entry;
    m.functions
        .iter_mut()
        .find(|f| f.id == member)
        .unwrap()
        .asynchronous = true;
    m.functions
        .iter_mut()
        .find(|f| f.id == entry)
        .unwrap()
        .asynchronous = true;
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.asynchronous = true;
    f.code = vec![
        Op::Const(Value::Int(0)),
        Op::ContextCreate(descriptor),
        Op::AwaitContext(member),
        Op::Const(Value::Int(0)),
        Op::ContextCreate(descriptor),
        Op::ContextFunctionRef(member),
        Op::AwaitIndirect,
        Op::VStackCreate(worker),
        Op::VStackFunctionRef(entry),
        Op::AwaitIndirect,
        Op::Const(Value::Int(42)),
        Op::Return,
    ];
    assert!(verifier::verify(&m).is_ok());
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code[2] = Op::CallContext(member);
    assert!(verifier::verify(&m)
        .unwrap_err()
        .contains("invalid async execution call"));
}

#[test]
fn typed_callable_receiver_ambiguity_is_rejected() {
    let mut m = fixture();
    let inner = Type::Reference(ReferenceType::Callable {
        asynchronous: false,
        signature: Arc::new(Signature {
            args: vec![],
            result: None,
        }),
    });
    let outer = Type::Reference(ReferenceType::Callable {
        asynchronous: false,
        signature: Arc::new(Signature {
            args: vec![inner.clone()],
            result: None,
        }),
    });
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code = vec![
        Op::Const(Value::zero(outer)),
        Op::Const(Value::zero(inner)),
        Op::CallIndirect,
        Op::Const(Value::Int(42)),
        Op::Return,
    ];
    assert!(verifier::verify(&m)
        .unwrap_err()
        .contains("ambiguous execution receiver"));
}

#[test]
fn exact_version_guest_import_can_be_captured_but_native_import_cannot() {
    let registry = nexa::contracts::Registry::default();
    let lib = compiler::compile_named(
        &["export fn Answer() int {\n\treturn 42;\n}\n"],
        true,
        Some("demo/leaf"),
        &[],
        &registry,
    )
    .unwrap();
    let libs = vec![("demo/leaf".into(), binary::encode(&lib).unwrap())];
    let mut m = compiler::compile(
        &["@use leaf \"demo/leaf\"\nexport fn Evaluate() int {\n\treturn leaf::Answer();\n}\n"],
        false,
        &libs,
    )
    .unwrap();
    let import = m
        .imports
        .iter()
        .find(|i| i.alias == "demo/leaf")
        .unwrap()
        .id;
    m.functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .code = vec![Op::FunctionRefImport(import), Op::CallIndirect, Op::Return];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));

    let mut native = compiler::compile(
        &["@use math \"std/math\"\nexport fn Evaluate() int {\n\treturn math::Abs(1);\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let import = native
        .imports
        .iter()
        .find(|i| i.alias == "std/math")
        .unwrap()
        .id;
    native
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .code = vec![
        Op::FunctionRefImport(import),
        Op::Const(Value::Int(1)),
        Op::CallIndirect,
        Op::Return,
    ];
    assert!(verifier::verify(&native)
        .unwrap_err()
        .contains("requires versioned guest import"));
}

// The current source languages need no new syntax: exercise the wire and
// verifier using hand-built instructions on normal compiler-created modules.
fn cross_module_fixture() -> (Module, Module) {
    let registry = nexa::contracts::Registry::default();
    let mut lib = compiler::compile_named(&[
        "fn Member() {}\nfn Entry() {}\nexport fn MakeCounter() int {\n\treturn 1;\n}\nexport fn MakeWorker() int {\n\treturn 2;\n}\n"
    ], true, Some("demo/contexts"), &[], &registry).unwrap();
    let old = binary::encode(&lib).unwrap();
    let mut app = compiler::compile(&[
        "@use contexts \"demo/contexts\"\nexport fn Evaluate() int {\n\treturn contexts::MakeCounter() + contexts::MakeWorker();\n}\n"
    ], false, &[("demo/contexts".into(), old)]).unwrap();
    let context_id = Id::symbol("context", "Counter");
    let stack_id = Id::symbol("vstack", "Worker");
    let member = lib
        .functions
        .iter()
        .find(|f| f.name == "Member")
        .unwrap()
        .id;
    let entry = lib.functions.iter().find(|f| f.name == "Entry").unwrap().id;
    let local_context = reference("Counter", false);
    let local_stack = reference("Worker", true);
    let f = lib.functions.iter_mut().find(|f| f.id == member).unwrap();
    f.signature.args = vec![local_context.clone()];
    f.locals = vec![local_context.clone()];
    lib.execution.contexts.push(ContextDescriptor {
        id: context_id,
        name: "Counter".into(),
        version: SymbolVersion::INITIAL,
        slots: vec![ContextSlot {
            name: "value".into(),
            ty: Type::Int,
            read: Visibility::Public,
            write: Visibility::Private,
        }],
        members: vec![ContextMember {
            target: member,
            visibility: Visibility::Public,
        }],
    });
    lib.execution.vstacks.push(VStackDescriptor {
        id: stack_id,
        name: "Worker".into(),
        version: SymbolVersion::INITIAL,
        entry,
        members: vec![ContextMember {
            target: entry,
            visibility: Visibility::Public,
        }],
    });
    let f = lib
        .functions
        .iter_mut()
        .find(|f| f.name == "MakeCounter")
        .unwrap();
    f.signature.result = Some(local_context);
    f.code = vec![
        Op::Const(Value::Int(42)),
        Op::ContextCreate(context_id),
        Op::Return,
    ];
    let f = lib
        .functions
        .iter_mut()
        .find(|f| f.name == "MakeWorker")
        .unwrap();
    f.signature.result = Some(local_stack);
    f.code = vec![Op::VStackCreate(stack_id), Op::Return];
    lib.function_exports = lib
        .functions
        .iter()
        .filter(|f| f.exported && f.owner.is_none())
        .map(nexa::FunctionExport::initial)
        .collect();
    let exports = descriptor_exports(&lib).unwrap();
    app.execution.imports = exports.clone();
    let external_context = Type::Reference(ReferenceType::Context(exports[0].identity.clone()));
    let external_stack = Type::Reference(ReferenceType::VStack(exports[1].identity.clone()));
    let i = app
        .imports
        .iter_mut()
        .find(|i| i.symbol == "MakeCounter")
        .unwrap();
    i.signature.result = Some(external_context.clone());
    let context_factory = i.id;
    let i = app
        .imports
        .iter_mut()
        .find(|i| i.symbol == "MakeWorker")
        .unwrap();
    i.signature.result = Some(external_stack.clone());
    let stack_factory = i.id;
    let f = app
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.asynchronous = true;
    f.locals = vec![external_context, external_stack];
    f.code = vec![
        Op::FunctionRefImport(context_factory),
        Op::CallIndirect,
        Op::StoreLocal(0),
        Op::LoadLocal(0),
        Op::CallContext(member),
        Op::LoadLocal(0),
        Op::ContextFunctionRef(member),
        Op::CallIndirect,
        Op::CallImport(stack_factory),
        Op::StoreLocal(1),
        Op::LoadLocal(1),
        Op::VStackFunctionRef(entry),
        Op::CallIndirect,
        Op::LoadLocal(1),
        Op::VStackStart,
        Op::LoadLocal(1),
        Op::VStackStatus,
        Op::Pop,
        Op::LoadLocal(1),
        Op::VStackJoin,
        Op::LoadLocal(0),
        Op::ContextLoad(0),
        Op::Return,
    ];
    (app, lib)
}

#[test]
fn external_reference_contracts_roundtrip_link_and_join() {
    let (app, lib) = cross_module_fixture();
    let lib_bytes = binary::encode(&lib).unwrap();
    let app_bytes = binary::encode(&app).unwrap();
    let mut expected = lib.clone();
    expected.language = if expected.ui.is_some() {
        nexa::Language::Sharp
    } else {
        nexa::Language::PlusPlus
    };
    assert_eq!(binary::decode(&lib_bytes).unwrap(), expected);
    assert_eq!(binary::decode(&app_bytes).unwrap(), app);
    assert_eq!(
        binary::read_linking_metadata(&lib_bytes)
            .unwrap()
            .2
            .descriptor_exports,
        app.execution.imports
    );
    assert_eq!(
        binary::read_linking_metadata(&app_bytes)
            .unwrap()
            .2
            .descriptor_imports,
        app.execution.imports
    );
    let libs = [("demo/contexts".into(), lib_bytes)];
    assert!(nexa::linker::Program::check_links(&app_bytes, &libs).is_ok());
    let program = Program::link(&app_bytes, &libs).unwrap();
    let mut vm = Vm::new(program, Limits::default()).unwrap();
    let entry = app
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    assert_eq!(
        vm.start(entry, &[]).unwrap(),
        nexa::vm::Execution::AwaitingStack
    );
    assert_eq!(
        vm.poll().unwrap(),
        Some(nexa::vm::Execution::Completed(None))
    );
    assert_eq!(
        vm.poll().unwrap(),
        Some(nexa::vm::Execution::Completed(Some(Value::Int(42))))
    );
}

#[test]
fn external_reference_contracts_cannot_grant_private_access_or_change_provider_abi() {
    let (app, lib) = cross_module_fixture();
    let libs = [("demo/contexts".into(), binary::encode(&lib).unwrap())];
    let mut private = app.clone();
    let f = private
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    let insert = f.code.len() - 3;
    drop(f.code.splice(
        insert..insert,
        [
            Op::LoadLocal(0),
            Op::Const(Value::Int(7)),
            Op::ContextStore(0),
        ],
    ));
    assert!(verifier::verify(&private)
        .unwrap_err()
        .contains("private context slot write"));
    // Forging the import's visibility permits local verification but not linking.
    private.execution.imports[0].slots[0].write = Visibility::Public;
    let forged = binary::encode(&private).unwrap();
    assert!(nexa::linker::Program::check_links(&forged, &libs)
        .unwrap_err()
        .contains("execution descriptor contract mismatch"));
    let mut changed = lib.clone();
    changed.execution.contexts[0].members[0].visibility = Visibility::Private;
    let changed = [("demo/contexts".into(), binary::encode(&changed).unwrap())];
    assert!(nexa::linker::Program::check_links(&binary::encode(&app).unwrap(), &changed).is_err());
    let mut missing = app.clone();
    missing.execution.imports.remove(0);
    assert!(verifier::verify(&missing)
        .unwrap_err()
        .contains("unresolved execution descriptor"));
    let mut wrong_version = app;
    let mut extra = wrong_version.execution.imports[0].clone();
    extra.identity.version = SymbolVersion { major: 2, minor: 0 };
    wrong_version.execution.imports.push(extra);
    assert!(
        nexa::linker::Program::check_links(&binary::encode(&wrong_version).unwrap(), &libs)
            .unwrap_err()
            .contains("execution descriptor contract mismatch")
    );
}

#[test]
fn descriptor_export_header_is_checked_against_body() {
    let (_, lib) = cross_module_fixture();
    let mut bytes = binary::encode(&lib).unwrap();
    let mut key = Vec::new();
    key.extend([0x0b, "demo/contexts".len() as u8]);
    key.extend(b"demo/contexts");
    key.extend([0x0b, "Counter".len() as u8]);
    key.extend(b"Counter");
    let (start, len) = common::section_offset(&bytes, binary::nxbf::LINK);
    let offset = bytes[start..start + len]
        .windows(key.len())
        .position(|w| w == key.as_slice())
        .unwrap()
        + start
        + key.len();
    bytes[offset..offset + 8].copy_from_slice(&2u64.to_le_bytes());
    assert!(binary::read_linking_metadata(&bytes).is_ok());
    assert!(binary::decode(&bytes)
        .unwrap_err()
        .contains("execution descriptor export contract mismatch"));
}

#[test]
fn two_descriptor_versions_can_coexist_without_aliasing() {
    let (mut app, mut lib) = cross_module_fixture();
    let mut second = lib.execution.contexts[0].clone();
    second.id = Id::symbol("context", "CounterV2");
    second.version = SymbolVersion { major: 2, minor: 0 };
    second.members.clear();
    second.slots[0].ty = Type::Bool;
    lib.execution.contexts.push(second);
    let exports = descriptor_exports(&lib).unwrap();
    let version_two = exports
        .iter()
        .find(|c| c.identity.name == "Counter" && c.identity.version.major == 2)
        .unwrap()
        .clone();
    app.execution.imports.push(version_two);
    let lib_bytes = binary::encode(&lib).unwrap();
    let app_bytes = binary::encode(&app).unwrap();
    let libs = [("demo/contexts".into(), lib_bytes)];
    assert!(nexa::linker::Program::check_links(&app_bytes, &libs).is_ok());
    let mut bad = lib;
    bad.execution.contexts[1].version = SymbolVersion::INITIAL;
    assert!(verifier::verify(&bad)
        .unwrap_err()
        .contains("duplicate execution descriptor"));
}

// Phase 5 uses the existing compiler for ordinary function declarations and
// supplies the context bytecode directly, without introducing source syntax.
fn data_context_fixture() -> Module {
    let mut m = compiler::compile(&[
        "export fn Init() {}\nexport fn Read() int {\n\treturn 0;\n}\nexport fn Write() {}\nexport fn Fail() int {\n\treturn 0;\n}\nexport fn Equal() bool {\n\treturn false;\n}\nexport fn Clear() {}\n"
    ], false, &[]).unwrap();
    let ty = reference("Counter", false);
    let descriptor = Id::symbol("context", "Counter");
    m.execution.contexts.push(ContextDescriptor {
        id: descriptor,
        name: "Counter".into(),
        version: SymbolVersion::INITIAL,
        slots: vec![ContextSlot {
            name: "value".into(),
            ty: Type::Int,
            read: Visibility::Public,
            write: Visibility::Public,
        }],
        members: vec![],
    });
    let state = m.states.len() as u64;
    m.states.push(nexa::State {
        name: "counter".into(),
        initial: Value::zero(ty.clone()),
        storage: nexa::Storage::State,
    });
    let f = m.functions.iter_mut().find(|f| f.name == "Init").unwrap();
    f.code = vec![
        Op::Const(Value::Int(7)),
        Op::ContextCreate(descriptor),
        Op::StoreState(state),
        Op::Return,
    ];
    let f = m.functions.iter_mut().find(|f| f.name == "Read").unwrap();
    f.code = vec![Op::LoadState(state), Op::ContextLoad(0), Op::Return];
    let f = m.functions.iter_mut().find(|f| f.name == "Write").unwrap();
    f.locals = vec![ty.clone()];
    f.code = vec![
        Op::LoadState(state),
        Op::StoreLocal(0),
        Op::LoadLocal(0),
        Op::Const(Value::Int(42)),
        Op::ContextStore(0),
        Op::Return,
    ];
    let f = m.functions.iter_mut().find(|f| f.name == "Fail").unwrap();
    f.code = vec![
        Op::LoadState(state),
        Op::Const(Value::Int(99)),
        Op::ContextStore(0),
        Op::Const(Value::Int(1)),
        Op::Const(Value::Int(0)),
        Op::Div(Type::Int),
        Op::Return,
    ];
    let f = m.functions.iter_mut().find(|f| f.name == "Equal").unwrap();
    f.code = vec![
        Op::Const(Value::Int(7)),
        Op::ContextCreate(descriptor),
        Op::Const(Value::Int(7)),
        Op::ContextCreate(descriptor),
        Op::RefEqual,
        Op::Not,
        Op::LoadState(state),
        Op::LoadState(state),
        Op::RefEqual,
        Op::And,
        Op::Const(Value::zero(ty.clone())),
        Op::Const(Value::zero(ty.clone())),
        Op::RefEqual,
        Op::And,
        Op::Return,
    ];
    let f = m.functions.iter_mut().find(|f| f.name == "Clear").unwrap();
    f.code = vec![
        Op::Const(Value::zero(ty)),
        Op::StoreState(state),
        Op::Return,
    ];
    m
}

#[test]
fn data_context_alias_identity_and_transaction_rollback() {
    let m = data_context_fixture();
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert!(vm
        .invoke("Read", &[])
        .unwrap_err()
        .contains("null or invalid execution reference"));
    vm.invoke("Init", &[]).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(7)));
    vm.invoke("Write", &[]).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.invoke("Fail", &[]).is_err());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
    // Exhaust fuel immediately after changing the value to 99.
    vm.set_shared_fuel_budget(Some(3));
    assert!(vm
        .invoke("Fail", &[])
        .unwrap_err()
        .contains("shared instruction budget exhausted"));
    assert_eq!(vm.shared_fuel_remaining(), Some(0));
    vm.set_shared_fuel_budget(None);
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
    assert_eq!(vm.invoke("Equal", &[]).unwrap(), Some(Value::Bool(true)));
    let held = vm.shared_memory_used().unwrap();
    vm.invoke("Clear", &[]).unwrap();
    // The old state is a rollback root until Clear commits. Reclaim it
    // at that boundary, without requiring another guest invocation.
    assert!(vm.shared_memory_used().unwrap() < held);
    assert_eq!(vm.invoke("Equal", &[]).unwrap(), Some(Value::Bool(true)));
    assert!(vm.invoke("Read", &[]).is_err());
}

#[test]
fn data_context_private_slots_are_not_public_capabilities() {
    let mut m = data_context_fixture();
    m.execution.contexts[0].slots[0].write = Visibility::Private;
    assert!(verifier::verify(&m)
        .unwrap_err()
        .contains("private context slot write"));
    for name in ["Write", "Fail"] {
        let f = m.functions.iter_mut().find(|f| f.name == name).unwrap();
        f.code = if f.signature.result.is_some() {
            vec![Op::Const(Value::Int(0)), Op::Return]
        } else {
            vec![Op::Return]
        };
    }
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    // Creating an instance may initialize even a private-write slot.
    vm.invoke("Init", &[]).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(7)));
    m.execution.contexts[0].slots[0].read = Visibility::Private;
    assert!(verifier::verify(&m)
        .unwrap_err()
        .contains("private context slot read"));
}

#[test]
fn guest_data_context_cycle_is_collected() {
    let mut m = fixture();
    m.execution.vstacks.clear();
    let ty = reference("Counter", false);
    let descriptor = m.execution.contexts[0].id;
    m.execution.contexts[0].slots[0].ty = ty.clone();
    m.execution.contexts[0].slots[0].write = Visibility::Public;
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.locals = vec![ty.clone()];
    f.code = vec![
        Op::Const(Value::zero(ty)),
        Op::ContextCreate(descriptor),
        Op::StoreLocal(0),
        Op::LoadLocal(0),
        Op::LoadLocal(0),
        Op::ContextStore(0),
        Op::Const(Value::Int(42)),
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    let baseline = vm.shared_memory_used().unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    assert_eq!(vm.shared_memory_used().unwrap(), baseline);
}

#[test]
fn bound_context_private_slot_and_capture_survive_overwritten_receiver_local() {
    let mut m = fixture();
    m.execution.vstacks.clear();
    let descriptor = m.execution.contexts[0].id;
    let member = m.execution.contexts[0].members[0].target;
    let ty = reference("Counter", false);
    let f = m.functions.iter_mut().find(|f| f.id == member).unwrap();
    f.signature.result = Some(Type::Int);
    f.locals.push(ty.clone());
    f.code = vec![
        Op::LoadLocal(0),
        Op::StoreLocal(1),
        Op::Const(Value::zero(ty.clone())),
        Op::StoreLocal(0),
        Op::LoadLocal(1),
        Op::Const(Value::Int(42)),
        Op::ContextStore(0),
        Op::LoadLocal(1),
        Op::ContextLoad(0),
        Op::Return,
    ];
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code = vec![
        Op::Const(Value::Int(7)),
        Op::ContextCreate(descriptor),
        Op::ContextFunctionRef(member),
        Op::CallIndirect,
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    // Same descriptor does not grant access to another instance's private slot.
    let f = m.functions.iter_mut().find(|f| f.id == member).unwrap();
    f.code = vec![
        Op::Const(Value::Int(5)),
        Op::ContextCreate(descriptor),
        Op::ContextLoad(0),
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert!(vm
        .invoke("Evaluate", &[])
        .unwrap_err()
        .contains("private context slot read"));
}

#[test]
fn escaped_private_callable_does_not_grant_authority() {
    let mut m = compiler::compile(
        &["fn Factory() {}\nfn Secret() {}\nexport fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let factory = m.functions.iter().find(|f| f.name == "Factory").unwrap().id;
    let secret = m.functions.iter().find(|f| f.name == "Secret").unwrap().id;
    let descriptor = Id::symbol("context", "Counter");
    let ty = reference("Counter", false);
    let callable = Type::Reference(ReferenceType::Callable {
        asynchronous: false,
        signature: Arc::new(Signature {
            args: vec![],
            result: None,
        }),
    });
    m.execution.contexts.push(ContextDescriptor {
        id: descriptor,
        name: "Counter".into(),
        version: SymbolVersion::INITIAL,
        slots: vec![],
        members: vec![
            ContextMember {
                target: factory,
                visibility: Visibility::Public,
            },
            ContextMember {
                target: secret,
                visibility: Visibility::Private,
            },
        ],
    });
    for id in [factory, secret] {
        let f = m.functions.iter_mut().find(|f| f.id == id).unwrap();
        f.signature.args = vec![ty.clone()];
        f.locals = vec![ty.clone()];
    }
    let f = m.functions.iter_mut().find(|f| f.id == factory).unwrap();
    f.signature.result = Some(callable);
    f.code = vec![Op::FunctionRef(secret), Op::Return];
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code = vec![
        Op::ContextCreate(descriptor),
        Op::CallContext(factory),
        Op::CallIndirect,
        Op::Const(Value::Int(42)),
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert!(vm
        .invoke("Evaluate", &[])
        .unwrap_err()
        .contains("private execution member access"));
}

#[test]
fn local_async_context_and_indirect_calls() {
    let mut m = fixture();
    m.execution.vstacks.clear();
    let descriptor = m.execution.contexts[0].id;
    let member = m.execution.contexts[0].members[0].target;
    let f = m.functions.iter_mut().find(|f| f.id == member).unwrap();
    f.asynchronous = true;
    f.signature.result = Some(Type::Int);
    f.code = vec![Op::LoadLocal(0), Op::ContextLoad(0), Op::Return];
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.asynchronous = true;
    f.code = vec![
        Op::Const(Value::Int(20)),
        Op::ContextCreate(descriptor),
        Op::AwaitContext(member),
        Op::Const(Value::Int(22)),
        Op::ContextCreate(descriptor),
        Op::ContextFunctionRef(member),
        Op::AwaitIndirect,
        Op::Add(Type::Int),
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

#[test]
fn same_instance_direct_and_deferred_members_keep_their_binding() {
    let mut m = compiler::compile(&["fn Update() int {\n\treturn 0;\n}\nfn Change() {}\nfn Read() int {\n\treturn 0;\n}\nexport fn Evaluate() int {\n\treturn 0;\n}\n"], false, &[]).unwrap();
    let update = m.functions.iter().find(|f| f.name == "Update").unwrap().id;
    let change = m.functions.iter().find(|f| f.name == "Change").unwrap().id;
    let read = m.functions.iter().find(|f| f.name == "Read").unwrap().id;
    let descriptor = Id::symbol("context", "Counter");
    let ty = reference("Counter", false);
    m.execution.contexts.push(ContextDescriptor {
        id: descriptor,
        name: "Counter".into(),
        version: SymbolVersion::INITIAL,
        slots: vec![ContextSlot {
            name: "value".into(),
            ty: Type::Int,
            read: Visibility::Private,
            write: Visibility::Private,
        }],
        members: vec![
            ContextMember {
                target: update,
                visibility: Visibility::Public,
            },
            ContextMember {
                target: change,
                visibility: Visibility::Private,
            },
            ContextMember {
                target: read,
                visibility: Visibility::Public,
            },
        ],
    });
    for id in [update, change, read] {
        let f = m.functions.iter_mut().find(|f| f.id == id).unwrap();
        f.signature.args = vec![ty.clone()];
        f.locals = vec![ty.clone()];
    }
    let f = m.functions.iter_mut().find(|f| f.id == change).unwrap();
    f.code = vec![
        Op::LoadLocal(0),
        Op::Const(Value::Int(42)),
        Op::ContextStore(0),
        Op::Return,
    ];
    let f = m.functions.iter_mut().find(|f| f.id == read).unwrap();
    f.code = vec![Op::LoadLocal(0), Op::ContextLoad(0), Op::Return];
    let f = m.functions.iter_mut().find(|f| f.id == update).unwrap();
    f.code = vec![
        Op::LoadLocal(0),
        Op::Call(change),
        Op::LoadLocal(0),
        Op::DeferCall(change),
        Op::LoadLocal(0),
        Op::Call(read),
        Op::Return,
    ];
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code = vec![
        Op::Const(Value::Int(7)),
        Op::ContextCreate(descriptor),
        Op::CallContext(update),
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

// Keep the phase-2 virtual-stack fixture intact. This variant enables only
// context and callable execution; all stack instructions remain gated.
fn cross_context_fixture() -> (Module, Module) {
    let (mut app, mut lib) = cross_module_fixture();
    lib.execution.vstacks.clear();
    app.execution.imports.retain(|c| c.entry.is_none());
    let local = reference("Counter", false);
    let external = Type::Reference(ReferenceType::Context(
        app.execution.imports[0].identity.clone(),
    ));
    let local_slice = Type::Slice(Arc::new(local.clone()));
    let external_slice = Type::Slice(Arc::new(external.clone()));
    let member = lib.execution.contexts[0].members[0].target;
    let f = lib.functions.iter_mut().find(|f| f.id == member).unwrap();
    f.signature.result = Some(Type::Int);
    f.code = vec![
        Op::LoadLocal(0),
        Op::Const(Value::Int(21)),
        Op::ContextStore(0),
        Op::LoadLocal(0),
        Op::ContextLoad(0),
        Op::Return,
    ];
    // Repurpose the second ordinary export as an aggregate identity function.
    let f = lib
        .functions
        .iter_mut()
        .find(|f| f.name == "MakeWorker")
        .unwrap();
    f.signature.args = vec![local_slice.clone()];
    f.signature.result = Some(local_slice.clone());
    f.locals = vec![local_slice.clone()];
    f.code = vec![Op::LoadLocal(0), Op::Return];
    lib.function_exports = lib
        .functions
        .iter()
        .filter(|f| f.exported && f.owner.is_none())
        .map(nexa::FunctionExport::initial)
        .collect();
    app.execution.imports = descriptor_exports(&lib).unwrap();
    let factory = app
        .imports
        .iter()
        .find(|i| i.symbol == "MakeCounter")
        .unwrap()
        .id;
    let i = app
        .imports
        .iter_mut()
        .find(|i| i.symbol == "MakeWorker")
        .unwrap();
    i.signature.args = vec![external_slice.clone()];
    i.signature.result = Some(external_slice.clone());
    let echo = i.id;
    let f = app
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.signature.result = Some(Type::Bool);
    f.locals = vec![external.clone()];
    f.code = vec![
        Op::FunctionRefImport(factory),
        Op::CallIndirect,
        Op::StoreLocal(0),
        Op::LoadLocal(0),
        Op::CallContext(member),
        Op::Const(Value::Int(21)),
        Op::Eq(Type::Int),
        Op::LoadLocal(0),
        Op::ContextFunctionRef(member),
        Op::CallIndirect,
        Op::Const(Value::Int(21)),
        Op::Eq(Type::Int),
        Op::And,
        Op::LoadLocal(0),
        Op::Make(external_slice, 1),
        Op::CallImport(echo),
        Op::Const(Value::Int(0)),
        Op::Index,
        Op::LoadLocal(0),
        Op::RefEqual,
        Op::And,
        Op::LoadLocal(0),
        Op::ContextLoad(0),
        Op::Const(Value::Int(21)),
        Op::Eq(Type::Int),
        Op::And,
        Op::Return,
    ];
    (app, lib)
}

#[test]
fn cross_module_context_calls_and_aggregate_reference_identity() {
    let (app, lib) = cross_context_fixture();
    let libs = [("demo/contexts".into(), binary::encode(&lib).unwrap())];
    let bytes = binary::encode(&app).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Bool(true)));
}

#[test]
fn cross_module_null_literals_and_library_state_use_canonical_types() {
    let (mut app, mut lib) = cross_context_fixture();
    let local = reference("Counter", false);
    let ty = Type::Slice(Arc::new(local.clone()));
    let state = lib.states.len() as u64;
    lib.states.push(nexa::State {
        name: "saved".into(),
        initial: Value::zero(local.clone()),
        storage: nexa::Storage::State,
    });
    let f = lib
        .functions
        .iter_mut()
        .find(|f| f.name == "MakeWorker")
        .unwrap();
    f.code = vec![
        Op::Const(Value::zero(local)),
        Op::StoreState(state),
        Op::LoadState(state),
        Op::Make(ty, 1),
        Op::Return,
    ];
    let f = app
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    let echo = app
        .imports
        .iter()
        .find(|i| i.symbol == "MakeWorker")
        .unwrap()
        .id;
    let external = f.locals[0].clone();
    let slice = Type::Slice(Arc::new(external.clone()));
    f.code = vec![
        Op::Const(Value::zero(slice)),
        Op::CallImport(echo),
        Op::Const(Value::Int(0)),
        Op::Index,
        Op::Const(Value::zero(external)),
        Op::RefEqual,
        Op::Return,
    ];
    let libs = [("demo/contexts".into(), binary::encode(&lib).unwrap())];
    let bytes = binary::encode(&app).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Bool(true)));
}

#[test]
fn cross_module_bound_private_callable_cannot_escape_authority() {
    let (mut app, mut lib) = cross_context_fixture();
    let member = lib.execution.contexts[0].members[0].target;
    let secret = lib.functions.iter().find(|f| f.name == "Entry").unwrap().id;
    lib.execution.contexts[0].members.push(ContextMember {
        target: secret,
        visibility: Visibility::Private,
    });
    let local = reference("Counter", false);
    let f = lib.functions.iter_mut().find(|f| f.id == secret).unwrap();
    f.signature.args = vec![local.clone()];
    f.locals = vec![local];
    let callable = Type::Reference(ReferenceType::Callable {
        asynchronous: false,
        signature: Arc::new(Signature {
            args: vec![],
            result: None,
        }),
    });
    let f = lib.functions.iter_mut().find(|f| f.id == member).unwrap();
    f.signature.result = Some(callable);
    f.code = vec![Op::FunctionRef(secret), Op::Return];
    app.execution.imports = descriptor_exports(&lib).unwrap();
    let factory = app
        .imports
        .iter()
        .find(|i| i.symbol == "MakeCounter")
        .unwrap()
        .id;
    let f = app
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code = vec![
        Op::CallImport(factory),
        Op::CallContext(member),
        Op::CallIndirect,
        Op::Const(Value::Bool(true)),
        Op::Return,
    ];
    let libs = [("demo/contexts".into(), binary::encode(&lib).unwrap())];
    let bytes = binary::encode(&app).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    assert!(vm
        .invoke("Evaluate", &[])
        .unwrap_err()
        .contains("private execution member access"));
}

#[test]
fn cross_module_async_context_and_callable_dispatch() {
    let (mut app, mut lib) = cross_context_fixture();
    let member = lib.execution.contexts[0].members[0].target;
    lib.functions
        .iter_mut()
        .find(|f| f.id == member)
        .unwrap()
        .asynchronous = true;
    app.execution.imports = descriptor_exports(&lib).unwrap();
    let f = app
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.asynchronous = true;
    let mut bound = false;
    for op in &mut f.code {
        match op {
            Op::CallContext(id) => *op = Op::AwaitContext(*id),
            Op::ContextFunctionRef(_) => bound = true,
            Op::CallIndirect if bound => {
                *op = Op::AwaitIndirect;
                bound = false;
            }
            _ => {}
        }
    }
    let libs = [("demo/contexts".into(), binary::encode(&lib).unwrap())];
    let bytes = binary::encode(&app).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Bool(true)));
}

// Hand-built bytecode exercises the enabled controls without source syntax changes.
fn unstarted_stack_fixture() -> Module {
    let mut m = compiler::compile(&[
        "fn Entry() {}\nexport fn Create() {}\nexport fn Status() int {\n\treturn 0;\n}\nexport fn Set(int memory, int fuel) {}\nexport fn Cancel() {}\nexport fn Fail() int {\n\treturn 0;\n}\nexport fn Clear() {}\nexport fn Identity() bool {\n\treturn false;\n}\n"
    ], false, &[]).unwrap();
    let entry = m.functions.iter().find(|f| f.name == "Entry").unwrap().id;
    let descriptor = Id::symbol("vstack", "Worker");
    let ty = reference("Worker", true);
    m.execution.vstacks.push(VStackDescriptor {
        id: descriptor,
        name: "Worker".into(),
        version: SymbolVersion::INITIAL,
        entry,
        members: vec![ContextMember {
            target: entry,
            visibility: Visibility::Public,
        }],
    });
    let state = m.states.len() as u64;
    m.states.push(nexa::State {
        name: "worker".into(),
        initial: Value::zero(ty.clone()),
        storage: nexa::Storage::State,
    });
    for f in &mut m.functions {
        f.code = match f.name.as_str() {
            "Create" => vec![
                Op::VStackCreate(descriptor),
                Op::StoreState(state),
                Op::Return,
            ],
            "Status" => vec![Op::LoadState(state), Op::VStackStatus, Op::Return],
            "Set" => vec![
                Op::LoadState(state),
                Op::LoadLocal(0),
                Op::LoadLocal(1),
                Op::VStackSetBudget,
                Op::Return,
            ],
            "Cancel" => vec![Op::LoadState(state), Op::VStackCancel, Op::Return],
            "Fail" => vec![
                Op::LoadState(state),
                Op::VStackCancel,
                Op::Const(Value::Int(1)),
                Op::Const(Value::Int(0)),
                Op::Div(Type::Int),
                Op::Return,
            ],
            "Clear" => vec![
                Op::Const(Value::zero(ty.clone())),
                Op::StoreState(state),
                Op::Return,
            ],
            "Identity" => vec![
                Op::LoadState(state),
                Op::LoadState(state),
                Op::RefEqual,
                Op::VStackCreate(descriptor),
                Op::LoadState(state),
                Op::RefEqual,
                Op::Not,
                Op::And,
                Op::Return,
            ],
            _ => continue,
        };
    }
    m
}

#[test]
fn unstarted_stack_controls_identity_and_rollback() {
    let bytes = binary::encode(&unstarted_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert!(vm.invoke("Status", &[]).is_err());
    vm.invoke("Create", &[]).unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(0)));
    assert_eq!(vm.invoke("Identity", &[]).unwrap(), Some(Value::Bool(true)));
    for cap in [-1, 0, i64::MAX] {
        vm.invoke("Set", &[Value::Int(cap), Value::Int(cap)])
            .unwrap();
    }
    assert!(vm.invoke("Set", &[Value::Int(-2), Value::Int(0)]).is_err());
    assert!(vm.invoke("Set", &[Value::Int(0), Value::Int(-2)]).is_err());
    assert!(vm.invoke("Fail", &[]).is_err());
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(0)));
    vm.set_shared_fuel_budget(Some(2));
    assert!(vm
        .invoke("Cancel", &[])
        .unwrap_err()
        .contains("shared instruction budget exhausted"));
    vm.set_shared_fuel_budget(None);
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(0)));
    vm.invoke("Cancel", &[]).unwrap();
    vm.invoke("Cancel", &[]).unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(7)));
    assert!(vm.invoke("Set", &[Value::Int(0), Value::Int(0)]).is_err());
    vm.invoke("Create", &[]).unwrap();
    vm.cancel();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(7)));
    vm.invoke("Clear", &[]).unwrap();
    assert!(vm.invoke("Status", &[]).is_err());
}

#[test]
fn unstarted_stack_reference_crosses_library_boundary() {
    let (mut app, lib) = cross_module_fixture();
    let factory = app
        .imports
        .iter()
        .find(|i| i.symbol == "MakeWorker")
        .unwrap()
        .id;
    let f = app
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.asynchronous = false;
    f.code = vec![
        Op::CallImport(factory),
        Op::StoreLocal(1),
        Op::LoadLocal(1),
        Op::Const(Value::Int(-1)),
        Op::Const(Value::Int(0)),
        Op::VStackSetBudget,
        Op::LoadLocal(1),
        Op::VStackCancel,
        Op::LoadLocal(1),
        Op::VStackStatus,
        Op::Return,
    ];
    let libs = [("demo/contexts".into(), binary::encode(&lib).unwrap())];
    let bytes = binary::encode(&app).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(7)));
}

fn started_stack_fixture() -> Module {
    let mut m = compiler::compile(&[
        "fn Entry(int n) int {\n\treturn n;\n}\nexport fn Create() {}\nexport fn Start(int n) {}\nexport fn StartThenFail(int n) int {\n\treturn 0;\n}\nexport fn Status() int {\n\treturn 0;\n}\nexport fn Set(int memory, int fuel) {}\nexport fn Cancel() {}\nexport fn Read() int {\n\treturn 0;\n}\nexport fn Spawn(int n) {}\nexport fn Suspend() {}\nexport fn Resume() {}\nexport fn SuspendThenFail() int {\n\treturn 0;\n}\nexport fn ResumeThenFail() int {\n\treturn 0;\n}\n"
    ], false, &[]).unwrap();
    let entry = m.functions.iter().find(|f| f.name == "Entry").unwrap().id;
    let descriptor = Id::symbol("vstack", "Worker");
    m.execution.vstacks.push(VStackDescriptor {
        id: descriptor,
        name: "Worker".into(),
        version: SymbolVersion::INITIAL,
        entry,
        members: vec![ContextMember {
            target: entry,
            visibility: Visibility::Public,
        }],
    });
    let worker = m.states.len() as u64;
    m.states.push(nexa::State {
        name: "worker".into(),
        initial: Value::zero(reference("Worker", true)),
        storage: nexa::Storage::State,
    });
    let seen = m.states.len() as u64;
    m.states.push(nexa::State {
        name: "seen".into(),
        initial: Value::Int(0),
        storage: nexa::Storage::State,
    });
    for f in &mut m.functions {
        f.code = match f.name.as_str() {
            "Entry" => vec![
                Op::LoadState(seen),
                Op::Const(Value::Int(10)),
                Op::Mul(Type::Int),
                Op::LoadLocal(0),
                Op::Add(Type::Int),
                Op::StoreState(seen),
                Op::LoadLocal(0),
                Op::Return,
            ],
            "Create" => vec![
                Op::VStackCreate(descriptor),
                Op::StoreState(worker),
                Op::Return,
            ],
            "Start" => vec![
                Op::LoadState(worker),
                Op::LoadLocal(0),
                Op::VStackStart,
                Op::Return,
            ],
            "StartThenFail" => vec![
                Op::LoadState(worker),
                Op::LoadLocal(0),
                Op::VStackStart,
                Op::Const(Value::Int(1)),
                Op::Const(Value::Int(0)),
                Op::Div(Type::Int),
                Op::Return,
            ],
            "Status" => vec![Op::LoadState(worker), Op::VStackStatus, Op::Return],
            "Set" => vec![
                Op::LoadState(worker),
                Op::LoadLocal(0),
                Op::LoadLocal(1),
                Op::VStackSetBudget,
                Op::Return,
            ],
            "Cancel" => vec![Op::LoadState(worker), Op::VStackCancel, Op::Return],
            "Read" => vec![Op::LoadState(seen), Op::Return],
            "Spawn" => vec![
                Op::VStackCreate(descriptor),
                Op::LoadLocal(0),
                Op::VStackStart,
                Op::Return,
            ],
            "Suspend" => vec![Op::LoadState(worker), Op::VStackSuspend, Op::Return],
            "Resume" => vec![Op::LoadState(worker), Op::VStackResume, Op::Return],
            "SuspendThenFail" => vec![
                Op::LoadState(worker),
                Op::VStackSuspend,
                Op::Const(Value::Int(1)),
                Op::Const(Value::Int(0)),
                Op::Div(Type::Int),
                Op::Return,
            ],
            "ResumeThenFail" => vec![
                Op::LoadState(worker),
                Op::VStackResume,
                Op::Const(Value::Int(1)),
                Op::Const(Value::Int(0)),
                Op::Div(Type::Int),
                Op::Return,
            ],
            _ => continue,
        };
    }
    m
}

#[test]
fn unmount_cancels_started_stacks_even_before_first_dispatch() {
    let bytes = binary::encode(&started_stack_fixture()).unwrap();
    for suspended in [false, true] {
        let mut vm = Vm::new_with_capabilities(
            Program::link(&bytes, &[]).unwrap(),
            Limits::default(),
            nexa::vm::HostCapabilities {
                ui_enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        vm.mount().unwrap();
        vm.take_patches();
        vm.invoke("Create", &[]).unwrap();
        vm.take_patches();
        vm.invoke("Start", &[Value::Int(4)]).unwrap();
        vm.take_patches();
        if suspended {
            vm.invoke("Suspend", &[]).unwrap();
            vm.take_patches();
        }
        // Also cancel a queued start with no guest-held handle.
        vm.invoke("Spawn", &[Value::Int(7)]).unwrap();
        vm.take_patches();
        vm.unmount().unwrap();
        vm.take_patches();
        assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(7)));
        assert!(vm.poll().unwrap().is_none());
        vm.mount().unwrap();
        vm.take_patches();
        assert!(vm.poll().unwrap().is_none());
        assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    }
}

#[test]
fn restore_rejects_undispatched_and_suspended_starts() {
    let bytes = binary::encode(&started_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    let snapshot = vm.persistent_snapshot().unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.restore_persistent(&snapshot).unwrap(); // created, not started
    vm.invoke("Start", &[Value::Int(4)]).unwrap();
    assert!(vm
        .restore_persistent(&snapshot)
        .unwrap_err()
        .contains("idle VM"));
    vm.invoke("Suspend", &[]).unwrap();
    assert!(vm
        .restore_persistent(&snapshot)
        .unwrap_err()
        .contains("idle VM"));
    vm.invoke("Resume", &[]).unwrap();
    vm.poll().unwrap().unwrap();
    vm.restore_persistent(&snapshot).unwrap(); // completed
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
    vm.invoke("Spawn", &[Value::Int(7)]).unwrap();
    assert!(vm.restore_persistent(&snapshot).is_err());
    vm.cancel();
    vm.restore_persistent(&snapshot).unwrap();
}

#[test]
fn cancellation_and_completion_reclaim_unreferenced_stack_allocations() {
    let bytes = binary::encode(&started_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    let baseline = vm.shared_memory_used().unwrap();
    vm.invoke("Spawn", &[Value::Int(2)]).unwrap();
    assert!(vm.shared_memory_used().unwrap() > baseline);
    vm.cancel();
    assert_eq!(vm.shared_memory_used().unwrap(), baseline);
    vm.invoke("Spawn", &[Value::Int(7)]).unwrap();
    vm.poll().unwrap().unwrap();
    assert_eq!(vm.shared_memory_used().unwrap(), baseline);
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(7)));
}

#[test]
fn stack_start_is_transactional_and_runs_once() {
    use nexa::vm::Execution;
    let bytes = binary::encode(&started_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    assert!(vm.invoke("StartThenFail", &[Value::Int(9)]).is_err());
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm.poll().unwrap().is_none());
    vm.invoke("Start", &[Value::Int(4)]).unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(1)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm.invoke("Start", &[Value::Int(8)]).is_err());
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(4)));
    vm.invoke("Cancel", &[]).unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn ready_stack_roots_preserve_unreferenced_work_and_fifo_order() {
    let bytes = binary::encode(&started_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Spawn", &[Value::Int(2)]).unwrap();
    vm.invoke("Spawn", &[Value::Int(7)]).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm.poll().unwrap().is_some());
    assert!(vm.poll().unwrap().is_some());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(27)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn stack_cancellation_and_fuel_exhaustion_do_not_publish_failed_writes() {
    let bytes = binary::encode(&started_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(4)]).unwrap();
    vm.invoke("Cancel", &[]).unwrap();
    assert!(vm.poll().unwrap().is_none());
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(7)));
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Set", &[Value::Int(-1), Value::Int(6)]).unwrap();
    vm.invoke("Start", &[Value::Int(8)]).unwrap();
    vm.set_shared_fuel_budget(Some(20));
    assert!(vm
        .poll()
        .unwrap_err()
        .contains("virtual stack instruction budget exhausted"));
    assert_eq!(vm.shared_fuel_remaining(), Some(14));
    vm.set_shared_fuel_budget(None);
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(6)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
}

#[test]
fn stack_start_preflights_individual_memory_cap() {
    let bytes = binary::encode(&started_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Set", &[Value::Int(0), Value::Int(-1)]).unwrap();
    assert!(vm
        .invoke("Start", &[Value::Int(4)])
        .unwrap_err()
        .contains("virtual stack logical memory budget exceeded"));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn stack_quantum_pause_preserves_frames_and_cancel_rolls_back() {
    use nexa::vm::Execution;
    let bytes = binary::encode(&started_stack_fixture()).unwrap();
    let mut vm = Vm::new(
        Program::link(&bytes, &[]).unwrap(),
        Limits {
            fuel: 6,
            ..Limits::default()
        },
    )
    .unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(4)]).unwrap();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Paused));
    assert!(!vm.can_poll());
    vm.stop_execution().unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(7)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(8)]).unwrap();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Paused));
    assert_eq!(vm.resume_execution().unwrap(), Execution::Completed(None));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(8)));
}

#[test]
fn stack_member_capture_does_not_start_or_mutate_target_frames() {
    let mut m = started_stack_fixture();
    let entry = m.execution.vstacks[0].entry;
    let worker = m.states.iter().position(|s| s.name == "worker").unwrap() as u64;
    m.functions
        .iter_mut()
        .find(|f| f.name == "Read")
        .unwrap()
        .code = vec![
        Op::LoadState(worker),
        Op::VStackFunctionRef(entry),
        Op::Const(Value::Int(42)),
        Op::CallIndirect,
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm.poll().unwrap().is_none());
}

fn yielding_stack_fixture() -> Module {
    let mut m = started_stack_fixture();
    let seen = m.states.iter().position(|s| s.name == "seen").unwrap() as u64;
    let entry = m.functions.iter_mut().find(|f| f.name == "Entry").unwrap();
    entry.asynchronous = true;
    // Append the argument to the shared log, yield, and append it again.
    let write = vec![
        Op::LoadState(seen),
        Op::Const(Value::Int(10)),
        Op::Mul(Type::Int),
        Op::LoadLocal(0),
        Op::Add(Type::Int),
        Op::StoreState(seen),
    ];
    entry.code = write.clone();
    entry.code.push(Op::VStackYield);
    entry.code.extend(write);
    entry.code.extend([Op::LoadLocal(0), Op::Return]);
    m
}

#[test]
fn stack_yield_commits_and_requeues_behind_earlier_starts() {
    use nexa::vm::Execution;
    let bytes = binary::encode(&yielding_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Spawn", &[Value::Int(2)]).unwrap();
    vm.invoke("Spawn", &[Value::Int(7)]).unwrap();
    for seen in [2, 27, 272, 2727] {
        assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
        assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(seen)));
    }
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn cancellation_after_yield_retains_committed_state_and_discards_continuation() {
    let bytes = binary::encode(&yielding_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(4)]).unwrap();
    vm.poll().unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(1)));
    vm.invoke("Cancel", &[]).unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(7)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(4)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn yield_preserves_lifetime_fuel_and_rolls_back_only_later_turn() {
    let bytes = binary::encode(&yielding_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    // First turn: six log instructions + yield. Second turn runs the next six
    // log instructions, but cannot execute the return-value load.
    vm.invoke("Set", &[Value::Int(-1), Value::Int(13)]).unwrap();
    vm.invoke("Start", &[Value::Int(5)]).unwrap();
    vm.poll().unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(5)));
    assert!(vm
        .poll()
        .unwrap_err()
        .contains("virtual stack instruction budget exhausted"));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(5)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(6)));
}

#[test]
fn async_main_cannot_yield_as_virtual_stack() {
    let mut m = fixture();
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.asynchronous = true;
    f.code = vec![Op::VStackYield, Op::Const(Value::Int(42)), Op::Return];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert!(vm
        .invoke("Evaluate", &[])
        .unwrap_err()
        .contains("yield requires a started async virtual stack"));
}

#[test]
fn stack_suspend_before_dispatch_and_resume_joins_fifo_tail() {
    let bytes = binary::encode(&started_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    assert!(vm.invoke("Resume", &[]).is_err());
    assert!(vm.invoke("Suspend", &[]).is_err());
    vm.invoke("Start", &[Value::Int(2)]).unwrap();
    assert!(vm.invoke("SuspendThenFail", &[]).is_err());
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(1)));
    vm.invoke("Suspend", &[]).unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(3)));
    assert!(vm.poll().unwrap().is_none());
    assert!(vm.invoke("ResumeThenFail", &[]).is_err());
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(3)));
    vm.invoke("Spawn", &[Value::Int(7)]).unwrap();
    vm.invoke("Resume", &[]).unwrap();
    assert!(vm.invoke("Resume", &[]).is_err());
    vm.poll().unwrap().unwrap();
    vm.poll().unwrap().unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(72)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
}

#[test]
fn suspended_yield_keeps_frames_and_budget() {
    let bytes = binary::encode(&yielding_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Set", &[Value::Int(-1), Value::Int(15)]).unwrap();
    vm.invoke("Start", &[Value::Int(4)]).unwrap();
    vm.poll().unwrap().unwrap();
    vm.invoke("Suspend", &[]).unwrap();
    assert!(vm.poll().unwrap().is_none());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(4)));
    vm.invoke("Resume", &[]).unwrap();
    vm.poll().unwrap().unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(44)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
}

#[test]
fn async_stack_self_suspends_at_commit_and_resumes_after_instruction() {
    let mut m = yielding_stack_fixture();
    let worker = m.states.iter().position(|s| s.name == "worker").unwrap() as u64;
    let f = m.functions.iter_mut().find(|f| f.name == "Entry").unwrap();
    let index = f
        .code
        .iter()
        .position(|op| matches!(op, Op::VStackYield))
        .unwrap();
    f.code
        .splice(index..=index, [Op::LoadState(worker), Op::VStackSuspend]);
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(6)]).unwrap();
    vm.poll().unwrap().unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(3)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(6)));
    assert!(vm.poll().unwrap().is_none());
    vm.invoke("Resume", &[]).unwrap();
    vm.poll().unwrap().unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(66)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
}

#[test]
fn suspended_host_wait_preserves_response_and_resume_order() {
    use nexa::vm::Execution;
    let mut m = started_stack_fixture();
    let registry = nexa::contracts::parse("function - demo Echo int int").unwrap();
    let host = nexa::contracts::function_id("demo", "Echo");
    m.hosts.push(registry.function(host).unwrap().clone());
    let seen = m.states.iter().position(|s| s.name == "seen").unwrap() as u64;
    let f = m.functions.iter_mut().find(|f| f.name == "Entry").unwrap();
    f.asynchronous = true;
    f.code = vec![
        Op::LoadLocal(0),
        Op::AwaitHost(host),
        Op::StoreState(seen),
        Op::LoadState(seen),
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    for response_first in [true, false] {
        let mut vm = Vm::new(
            Program::link_with_registry(&bytes, &[], &registry).unwrap(),
            Limits::default(),
        )
        .unwrap();
        vm.invoke("Create", &[]).unwrap();
        vm.invoke("Start", &[Value::Int(4)]).unwrap();
        let Some(Execution::AwaitingHost(request)) = vm.poll().unwrap() else {
            panic!("expected host await");
        };
        vm.invoke("Suspend", &[]).unwrap();
        assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(3)));
        assert!(vm
            .resume(request.sequence, Some(Value::Bool(true)))
            .is_err());
        if response_first {
            assert_eq!(
                vm.resume(request.sequence, Some(Value::Int(42))).unwrap(),
                Execution::Completed(None)
            );
            assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(3)));
            assert!(vm.poll().unwrap().is_none());
            assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
            assert!(vm.resume(request.sequence, Some(Value::Int(42))).is_err());
            vm.invoke("Resume", &[]).unwrap();
            vm.poll().unwrap().unwrap();
        } else {
            vm.invoke("Resume", &[]).unwrap();
            assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(4)));
            assert!(vm.poll().unwrap().is_none());
            assert_eq!(
                vm.resume(request.sequence, Some(Value::Int(42))).unwrap(),
                Execution::Completed(None)
            );
        }
        assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
        assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
    }
}

fn joining_stack_fixture() -> Module {
    let mut m = started_stack_fixture();
    let worker = m.states.iter().position(|s| s.name == "worker").unwrap() as u64;
    let f = m.functions.iter_mut().find(|f| f.name == "Read").unwrap();
    f.asynchronous = true;
    f.code = vec![Op::LoadState(worker), Op::VStackJoin, Op::Return];
    m
}

#[test]
fn join_waits_without_polling_and_returns_repeatable_typed_result() {
    use nexa::vm::Execution;
    let bytes = binary::encode(&joining_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    assert!(vm.invoke("Read", &[]).unwrap_err().contains("unstarted"));
    vm.invoke("Start", &[Value::Int(42)]).unwrap();
    vm.invoke("Suspend", &[]).unwrap();
    assert!(vm.invoke("Read", &[]).unwrap_err().contains("join pending"));
    let entry = joining_stack_fixture()
        .functions
        .iter()
        .find(|f| f.name == "Read")
        .unwrap()
        .id;
    assert_eq!(vm.start(entry, &[]).unwrap(), Execution::AwaitingStack);
    assert!(vm.poll().unwrap().is_none());
    vm.invoke("Resume", &[]).unwrap();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(
        vm.poll().unwrap(),
        Some(Execution::Completed(Some(Value::Int(42))))
    );
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn join_propagates_cancelled_and_failed_target() {
    let bytes = binary::encode(&joining_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(42)]).unwrap();
    let entry = joining_stack_fixture()
        .functions
        .iter()
        .find(|f| f.name == "Read")
        .unwrap()
        .id;
    assert_eq!(
        vm.start(entry, &[]).unwrap(),
        nexa::vm::Execution::AwaitingStack
    );
    vm.invoke("Cancel", &[]).unwrap();
    assert!(vm
        .poll()
        .unwrap_err()
        .contains("joined virtual stack cancelled"));
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Set", &[Value::Int(-1), Value::Int(0)]).unwrap();
    vm.invoke("Start", &[Value::Int(42)]).unwrap();
    let entry = joining_stack_fixture()
        .functions
        .iter()
        .find(|f| f.name == "Read")
        .unwrap()
        .id;
    assert_eq!(
        vm.start(entry, &[]).unwrap(),
        nexa::vm::Execution::AwaitingStack
    );
    assert!(vm
        .poll()
        .unwrap_err()
        .contains("virtual stack instruction budget exhausted"));
    assert!(vm
        .poll()
        .unwrap_err()
        .contains("joined virtual stack failed: virtual stack instruction budget exhausted"));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn self_join_fails_instead_of_waiting() {
    let mut m = started_stack_fixture();
    let worker = m.states.iter().position(|s| s.name == "worker").unwrap() as u64;
    let entry = m.functions.iter_mut().find(|f| f.name == "Entry").unwrap();
    entry.asynchronous = true;
    entry.code = vec![Op::LoadState(worker), Op::VStackJoin, Op::Return];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(1)]).unwrap();
    assert!(vm.poll().unwrap_err().contains("self-join"));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(6)));
    assert!(vm.poll().unwrap().is_none());
}

// A and B have independent frames and choose one another via the argument.
fn two_joiners_fixture() -> Module {
    let mut m = started_stack_fixture();
    let worker = m.states.iter().position(|s| s.name == "worker").unwrap() as u64;
    let other = m.states.len() as u64;
    m.states.push(nexa::State {
        name: "other".into(),
        initial: Value::zero(reference("Worker", true)),
        storage: nexa::Storage::State,
    });
    let descriptor = m.execution.vstacks[0].id;
    let f = m.functions.iter_mut().find(|f| f.name == "Spawn").unwrap();
    f.code = vec![
        Op::VStackCreate(descriptor),
        Op::StoreState(other),
        Op::LoadState(other),
        Op::LoadLocal(0),
        Op::VStackStart,
        Op::Return,
    ];
    let entry = m.functions.iter_mut().find(|f| f.name == "Entry").unwrap();
    entry.asynchronous = true;
    entry.code = vec![
        Op::LoadLocal(0),
        Op::Const(Value::Int(1)),
        Op::Eq(Type::Int),
        Op::JumpFalse(7),
        Op::LoadState(other),
        Op::VStackJoin,
        Op::Return,
        Op::LoadState(worker),
        Op::VStackJoin,
        Op::Return,
    ];
    m
}

#[test]
fn cyclic_join_through_suspended_waiter_is_rejected() {
    let bytes = binary::encode(&two_joiners_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(1)]).unwrap();
    vm.invoke("Spawn", &[Value::Int(2)]).unwrap();
    vm.poll().unwrap().unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(4)));
    vm.invoke("Suspend", &[]).unwrap();
    assert!(vm.poll().unwrap_err().contains("join cycle"));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(3)));
    vm.invoke("Resume", &[]).unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(1)));
    assert!(vm
        .poll()
        .unwrap_err()
        .contains("joined virtual stack failed"));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(6)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn suspended_join_resumes_with_successful_result() {
    use nexa::vm::Execution;
    let mut m = two_joiners_fixture();
    let worker = m.states.iter().position(|s| s.name == "worker").unwrap() as u64;
    let entry = m.functions.iter_mut().find(|f| f.name == "Entry").unwrap();
    entry.code.truncate(7);
    entry.code.extend([Op::LoadLocal(0), Op::Return]);
    let read = m.functions.iter_mut().find(|f| f.name == "Read").unwrap();
    read.asynchronous = true;
    read.code = vec![Op::LoadState(worker), Op::VStackJoin, Op::Return];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(1)]).unwrap();
    vm.invoke("Spawn", &[Value::Int(2)]).unwrap();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    vm.invoke("Suspend", &[]).unwrap();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(3)));
    assert!(vm.poll().unwrap().is_none());
    vm.invoke("Resume", &[]).unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(1)));
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(2)));
}

#[test]
fn global_opcode_restriction_reaches_suspended_and_new_stacks() {
    use nexa::{RestrictionMode, RestrictionTarget};
    let bytes = binary::encode(&yielding_stack_fixture()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    let tag = binary::opcode_tag(&Op::Add(Type::Int));
    let expected = format!("restricted opcode: {tag}");
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(4)]).unwrap();
    vm.poll().unwrap().unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(4)));
    vm.invoke("Suspend", &[]).unwrap();
    vm.restrict_opcode(None, RestrictionTarget::Opcode(tag), RestrictionMode::Trap)
        .unwrap();
    assert!(vm.poll().unwrap().is_none());
    vm.invoke("Resume", &[]).unwrap();
    assert_eq!(
        vm.poll()
            .unwrap_err()
            .split(" [NXBC trace:")
            .next()
            .unwrap(),
        expected
    );
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(6)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(4)));
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(7)]).unwrap();
    assert_eq!(
        vm.poll()
            .unwrap_err()
            .split(" [NXBC trace:")
            .next()
            .unwrap(),
        expected
    );
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(4)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn local_opcode_restriction_reaches_existing_new_and_nested_descendants_only() {
    use nexa::{RestrictionMode, RestrictionTarget};
    let mut m = started_stack_fixture();
    let descriptor = m.execution.vstacks[0].id;
    let entry = m.functions.iter_mut().find(|f| f.name == "Entry").unwrap();
    let leaf = entry.code.clone();
    let tag = binary::opcode_tag(&Op::Add(Type::Int));
    // -1 is the parent, -2 an existing child that creates a grandchild.
    // Other arguments select the original arithmetic/logging leaf.
    entry.code = vec![
        Op::LoadLocal(0),
        Op::Const(Value::Int(-1)),
        Op::Eq(Type::Int),
        Op::JumpFalse(13),
        Op::VStackCreate(descriptor),
        Op::Const(Value::Int(-2)),
        Op::VStackStart,
        Op::RestrictOpcode(RestrictionTarget::Opcode(tag), RestrictionMode::Trap),
        Op::VStackCreate(descriptor),
        Op::Const(Value::Int(3)),
        Op::VStackStart,
        Op::Const(Value::Int(0)),
        Op::Return,
        Op::LoadLocal(0),
        Op::Const(Value::Int(-2)),
        Op::Eq(Type::Int),
        Op::JumpFalse(22),
        Op::VStackCreate(descriptor),
        Op::Const(Value::Int(2)),
        Op::VStackStart,
        Op::Const(Value::Int(0)),
        Op::Return,
    ];
    entry.code.extend(leaf);
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    let expected = format!("restricted opcode: {tag}");
    vm.invoke("Spawn", &[Value::Int(-1)]).unwrap();
    vm.poll().unwrap().unwrap(); // parent: both children queued
    vm.invoke("Spawn", &[Value::Int(7)]).unwrap(); // independent sibling
    vm.poll().unwrap().unwrap(); // existing child creates grandchild
    assert_eq!(
        vm.poll()
            .unwrap_err()
            .split(" [NXBC trace:")
            .next()
            .unwrap(),
        expected
    ); // new child
    vm.poll().unwrap().unwrap(); // independent sibling is not restricted
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(7)));
    assert_eq!(
        vm.poll()
            .unwrap_err()
            .split(" [NXBC trace:")
            .next()
            .unwrap(),
        expected
    ); // grandchild of existing child
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(7)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn local_opcode_restriction_survives_yield_suspend_and_attempted_weakening() {
    use nexa::{RestrictionMode, RestrictionTarget};
    let mut m = yielding_stack_fixture();
    let entry = m.functions.iter_mut().find(|f| f.name == "Entry").unwrap();
    let tag = binary::opcode_tag(&Op::Add(Type::Int));
    let target = RestrictionTarget::Opcode(tag);
    let yield_at = entry
        .code
        .iter()
        .position(|op| matches!(op, Op::VStackYield))
        .unwrap();
    entry.code.splice(
        yield_at..=yield_at,
        [
            Op::RestrictOpcode(target, RestrictionMode::Trap),
            Op::VStackYield,
            Op::RestrictOpcode(target, RestrictionMode::Skip),
        ],
    );
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Start", &[Value::Int(4)]).unwrap();
    vm.poll().unwrap().unwrap();
    vm.invoke("Suspend", &[]).unwrap();
    assert!(vm.poll().unwrap().is_none());
    vm.invoke("Resume", &[]).unwrap();
    assert_eq!(
        vm.poll()
            .unwrap_err()
            .split(" [NXBC trace:")
            .next()
            .unwrap(),
        format!("restricted opcode: {tag}")
    );
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(6)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(4)));
    vm.invoke("Spawn", &[Value::Int(7)]).unwrap();
    vm.poll().unwrap().unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(47)));
    assert_eq!(
        vm.poll()
            .unwrap_err()
            .split(" [NXBC trace:")
            .next()
            .unwrap(),
        format!("restricted opcode: {tag}")
    );
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn failed_nested_start_rolls_back_guest_state_but_not_security_inheritance() {
    use nexa::{RestrictionMode, RestrictionTarget};
    let mut m = started_stack_fixture();
    let worker = m.states.iter().position(|s| s.name == "worker").unwrap() as u64;
    let seen = m.states.iter().position(|s| s.name == "seen").unwrap() as u64;
    let entry = m.functions.iter_mut().find(|f| f.name == "Entry").unwrap();
    let leaf = entry.code.clone();
    let tag = binary::opcode_tag(&Op::Add(Type::Int));
    entry.code = vec![
        Op::LoadLocal(0),
        Op::Const(Value::Int(-1)),
        Op::Eq(Type::Int),
        Op::JumpFalse(14),
        Op::RestrictOpcode(RestrictionTarget::Opcode(tag), RestrictionMode::Trap),
        Op::LoadState(worker),
        Op::Const(Value::Int(9)),
        Op::VStackStart,
        Op::Const(Value::Int(99)),
        Op::StoreState(seen),
        Op::Const(Value::Int(1)),
        Op::Const(Value::Int(0)),
        Op::Div(Type::Int),
        Op::Return,
    ];
    entry.code.extend(leaf);
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Create", &[]).unwrap();
    vm.invoke("Spawn", &[Value::Int(-1)]).unwrap();
    let error = vm.poll().unwrap_err();
    assert!(
        error.contains("arithmetic overflow or zero divisor"),
        "unexpected error: {error}"
    );
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(0)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    assert!(vm.poll().unwrap().is_none());
    // A new start from the main stack may not erase the failed turn's
    // security ancestry, even though its guest start was rolled back.
    vm.invoke("Start", &[Value::Int(4)]).unwrap();
    assert_eq!(
        vm.poll()
            .unwrap_err()
            .split(" [NXBC trace:")
            .next()
            .unwrap(),
        format!("restricted opcode: {tag}")
    );
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(6)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    vm.invoke("Spawn", &[Value::Int(7)]).unwrap();
    vm.poll().unwrap().unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(7)));
    assert!(vm.poll().unwrap().is_none());
}
