//! Resource admission, unchanged wire boundaries and trusted host policy regressions.
use nexa::{
    vm::{Limits, MemoryLimits, Vm},
    *,
};
mod common;
use common::{compiler, Program};
use std::sync::Arc;

/// Round-trips the maximum slot count and executes the highest valid local index.
/// Panics on a compilation, validation, linking or execution regression.
#[test]
fn full_slot_count() {
    let mut m = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 1;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.locals = vec![Type::Int; 65_535];
    f.code = vec![Op::LoadLocal(65_534), Op::Return];
    let b = binary::encode(&m).unwrap();
    assert_eq!(binary::encode(&binary::decode(&b).unwrap()).unwrap(), b);
    let limits = Limits {
        memory: MemoryLimits {
            task: 8 * 1024 * 1024,
            ..MemoryLimits::default()
        },
        ..Limits::default()
    };
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(0)));
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.locals.push(Type::Int);
    assert!(verifier::verify(&m).is_err());
}

/// Accepts full u16 string and flat collection lengths; rejects one beyond the wire count.
/// Panics if valid values fail validation or malformed values are accepted.
#[test]
fn full_value_counts() {
    assert!(Value::text(&"x".repeat(65_535)).is_ok());
    assert!(Value::text(&"x".repeat(65_536)).is_err());
    let t = Type::Slice(Arc::new(Type::Byte));
    assert!(Value::make(t.clone(), vec![Value::Byte(0); 65_535]).is_ok());
    assert!(Value::make(t, vec![Value::Byte(0); 65_536]).is_err());
    assert!(Type::Array(65_535, Arc::new(Type::Byte)).validate().is_ok());
    // Nested dimensions are valid types; allocation remains subject to available memory.
    assert!(
        Type::Array(65_535, Arc::new(Type::Array(65_535, Arc::new(Type::Byte))))
            .validate()
            .is_ok()
    );
}

/// Deep type descriptors use the format, not a fixed validation depth.
#[test]
fn deep_type_descriptor_roundtrip() {
    let mut ty = Type::Byte;
    for _ in 0..48 {
        ty = Type::Optional(Arc::new(ty));
    }
    ty.validate().unwrap();
    let mut module = compiler::compile(
        &["state int deep = 0;\nexport fn Evaluate() int {\n\treturn 1;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    module.states[0].initial = Value::zero(ty);
    let binary = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&binary).unwrap(), module);
}

/// Aggregate values may contain more nodes than the former whole-value cap.
#[test]
fn large_nested_value_uses_collection_format_counts() {
    let inner_type = Type::Slice(Arc::new(Type::Byte));
    let inner = Value::Sequence(
        inner_type.clone(),
        vec![Value::Byte(1); FORMAT_COUNT].into(),
    );
    let value = Value::Sequence(
        Type::Slice(Arc::new(inner_type)),
        vec![inner.clone(), inner].into(),
    );
    value.validate().unwrap();
    let mut module = compiler::compile(
        &["state int deep = 0;\nexport fn Evaluate() int {\n\treturn 1;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    module.states[0].initial = value;
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
}

/// Verifies that a host can reject a frame before allocation and select a larger budget.
/// Panics if the host budget is ignored or the same valid program cannot run with a larger budget.
#[test]
fn host_controls_frame_budget() {
    let mut m = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.locals = vec![Type::Int; 100];
    let b = binary::encode(&m).unwrap();
    let mut limits = Limits {
        memory: MemoryLimits {
            task: 1024,
            ..MemoryLimits::default()
        },
        ..Limits::default()
    };
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert!(vm
        .invoke("Evaluate", &[])
        .unwrap_err()
        .contains("frame value budget"));
    // A new host-created VM may choose a different budget; the guest cannot.
    limits.memory.task = 16 * 1024;
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    // Zero disables the task cap; it does not prevent VM construction.
    limits.memory.task = 0;
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), limits).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

/// Round-trips a module larger than the previous one MiB admission threshold.
/// Panics if encoding, verification or decoding fails.
#[test]
fn larger_binary() {
    let mut m = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    for i in 0..17 {
        m.states.push(State {
            name: format!("large{i}"),
            initial: Value::text(&"x".repeat(65_535)).unwrap(),
            storage: Storage::State,
        });
    }
    let bytes = binary::encode(&m).unwrap();
    assert!(bytes.len() > 1024 * 1024);
    assert_eq!(
        binary::encode(&binary::decode(&bytes).unwrap()).unwrap(),
        bytes
    );
}

/// More than 256 operands are valid when the verification and task budgets fit.
#[test]
fn operand_stack_uses_memory_budget() {
    let mut m = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 1;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code = vec![Op::Const(Value::Int(1)); 512];
    f.code.extend(vec![Op::Pop; 511]);
    f.code.push(Op::Return);
    verifier::verify(&m).unwrap();
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(1)));
}

/// The callee cannot allocate a full independent task budget on top of its caller.
#[test]
fn nested_frames_share_task_budget() {
    let mut m = compiler::compile(
        &["fn Inner() int {\n\treturn 42;\n}\nexport fn Evaluate() int {\n\treturn Inner();\n}\n"],
        false,
        &[],
    )
    .unwrap();
    for f in &mut m.functions {
        f.locals = vec![Type::Int; 12];
    }
    let bytes = binary::encode(&m).unwrap();
    let mut limits = Limits {
        memory: MemoryLimits {
            task: 1200,
            ..MemoryLimits::default()
        },
        ..Limits::default()
    };
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), limits).unwrap();
    assert!(vm
        .invoke("Evaluate", &[])
        .unwrap_err()
        .contains("frame value budget"));
    limits.memory.task = 4096;
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), limits).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

/// Source file count and source bytes have no independent fixed admission ceiling.
#[test]
fn source_file_count_and_bytes_use_available_memory() {
    let mut sources = vec![""; 1_100];
    sources.push("export fn Evaluate() int {\n\treturn 42;\n}\n");
    let module = nexa_compiler::compiler::compile_named(
        &sources,
        true,
        Some("fixture"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    assert!(binary::decode(&binary::encode(&module).unwrap()).is_ok());
    let large = format!(
        "/**{}**/\nexport fn Evaluate() int {{\n\treturn 42;\n}}\n",
        " ".repeat((8 * 1024 * 1024) + 1)
    );
    let module = nexa_compiler::compiler::compile_named(
        &[&large],
        true,
        Some("fixture"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    assert!(binary::decode(&binary::encode(&module).unwrap()).is_ok());
}

/// Compiler-only constants no longer have a fixed aggregate source admission budget.
#[test]
fn constant_count_uses_available_memory() {
    let mut source = String::new();
    for i in 0..1_100 {
        source.push_str(&format!("const int c{i} = {i};\n"));
    }
    source.push_str("export fn Evaluate() int {\n\treturn c1099;\n}\n");
    let module = nexa_compiler::compiler::compile_named(
        &[&source],
        true,
        Some("fixture"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    assert!(binary::decode(&binary::encode(&module).unwrap()).is_ok());
    let mut large = format!("const string base = \"{}\";\n", "x".repeat(MAX_TEXT));
    for i in 0..130 {
        large.push_str(&format!("const string copy{i} = base;\n"));
    }
    assert!(nexa_compiler::compiler::compile_named(
        &[&large],
        true,
        Some("fixture"),
        &[],
        &contracts::Registry::default()
    )
    .is_ok());
}

/// Private type declarations retain type validation but no fixed source admission ceiling.
#[test]
fn private_type_count_uses_available_memory() {
    let mut source = String::new();
    for i in 0..1_100 {
        source.push_str(&format!("struct T{i} {{\n\tint value;\n}}\n"));
    }
    source.push_str("export fn Evaluate() int {\n\treturn 42;\n}\n");
    let module = nexa_compiler::compiler::compile_named(
        &[&source],
        true,
        Some("fixture"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    assert!(binary::decode(&binary::encode(&module).unwrap()).is_ok());

    let mut large = String::from("struct Wide {\n");
    for i in 0..200 {
        large.push_str(&format!("\tint f{i};\n"));
    }
    large.push_str("}\n");
    for i in 0..600 {
        large.push_str(&format!("struct T{i} {{\n\tWide value;\n}}\n"));
    }
    assert!(nexa_compiler::compiler::compile_named(
        &[&large],
        true,
        Some("fixture"),
        &[],
        &contracts::Registry::default()
    )
    .is_ok());

    // Adding an interface must not impose an unrelated fixed type count.
    source.push_str("interface Reader {\n\tRead() int;\n}\n");
    assert!(nexa_compiler::compiler::compile_named(
        &[&source],
        true,
        Some("fixture"),
        &[],
        &contracts::Registry::default()
    )
    .is_ok());
}

/// More than sixteen declared timers fit when the scheduler budget permits them.
#[test]
fn declared_timers_use_scheduler_budget() {
    let mut source = String::from("component Counter() {\n");
    for _ in 0..20 {
        source.push_str("\ttimer after 1 {}\n");
    }
    source.push_str("\tviewnml {\n\t\t<testRoot/>\n\t}\n}\ncomponent Main() {\n");
    for _ in 0..20 {
        source.push_str("\ttimer after 1 {}\n");
    }
    source.push_str("\tviewnml {\n\t\t<Counter/>\n\t}\n}\n");
    let module = compiler::compile(&[&source], false, &[]).unwrap();
    let bytes = binary::encode(&module).unwrap();
    let decoded = binary::decode(&bytes).unwrap();
    let view = decoded.ui.as_ref().unwrap();
    assert_eq!(view.timers.len(), 20);
    assert_eq!(view.components[0].timers.len(), 20);
    assert_eq!(binary::encode(&decoded).unwrap(), bytes);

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
    vm.advance_time(1).unwrap();
    for _ in 0..40 {
        assert!(vm.poll().unwrap().is_some());
        vm.take_patches();
    }
    assert!(vm.poll().unwrap().is_none());

    let limits = Limits {
        memory: MemoryLimits {
            task: 4096,
            ..MemoryLimits::default()
        },
        ..Limits::default()
    };
    let mut limited = Vm::new_with_capabilities(
        Program::link(&bytes, &[]).unwrap(),
        limits,
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(limited
        .mount()
        .unwrap_err()
        .contains("scheduler memory budget"));
    assert!(!limited.mounted());

    let mut invalid = decoded;
    let timers = &mut invalid.ui.as_mut().unwrap().timers;
    let duplicate = timers[0].clone();
    timers.push(duplicate);
    assert!(verifier::verify(&invalid).is_err());
}

/// Computed declarations share the existing generated-function admission limit.
#[test]
fn computed_count_uses_function_admission() {
    let mut source = String::from("component Counter() {\n");
    for i in 0..300 {
        source.push_str(&format!("\tcomputed c{i} = {i};\n"));
    }
    source.push_str("\tviewnml {\n\t\t<testRoot/>\n\t}\n}\ncomponent Main() {\n");
    for i in 0..300 {
        source.push_str(&format!("\tcomputed c{i} = {i};\n"));
    }
    source.push_str("\tviewnml {\n\t\t<Counter/>\n\t}\n}\n");
    let module = compiler::compile(&[&source], false, &[]).unwrap();
    let bytes = binary::encode(&module).unwrap();
    let decoded = binary::decode(&bytes).unwrap();
    let view = decoded.ui.as_ref().unwrap();
    assert_eq!(view.computed.len(), 300);
    assert_eq!(view.components[0].computed.len(), 300);
    assert_eq!(binary::encode(&decoded).unwrap(), bytes);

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

    let mut invalid = decoded;
    let computed = &mut invalid.ui.as_mut().unwrap().computed;
    let duplicate = computed[0];
    computed.push(duplicate);
    assert!(verifier::verify(&invalid).is_err());

    let mut larger = String::from("component Main() {\n");
    for i in 0..=1024 {
        larger.push_str(&format!("\tcomputed c{i} = {i};\n"));
    }
    larger.push_str("\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n");
    let module = compiler::compile(&[&larger], false, &[]).unwrap();
    assert_eq!(
        binary::decode(&binary::encode(&module).unwrap())
            .unwrap()
            .ui
            .unwrap()
            .computed
            .len(),
        1024 + 1
    );
}

/// Templates use the existing byte and structural budgets, not fixed node counts.
#[test]
fn template_nodes_share_module_allowance() {
    let registry = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let source = format!(
        "component Main() {{\n\tviewnml {{\n\t\t<column>{}</column>\n\t}}\n}}\n",
        "<text/>".repeat(300)
    );
    let module = compiler::compile_with_registry(&[&source], false, &[], &registry).unwrap();
    assert_eq!(module.ui.as_ref().unwrap().nodes.len(), 301);
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    let mut vm = Vm::new_with_capabilities(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    vm.mount().unwrap();
    assert_eq!(
        vm.take_patches()
            .patches
            .iter()
            .filter(|p| matches!(p, ui::Patch::Create { .. }))
            .count(),
        301
    );

    let wide = "<text/>".repeat(1100);
    let source = format!("component Other() {{\n\tviewnml {{\n\t\t<column>{wide}</column>\n\t}}\n}}\ncomponent Main() {{\n\tviewnml {{\n\t\t<column>{wide}</column>\n\t}}\n}}\n");
    let module = compiler::compile_with_registry(&[&source], false, &[], &registry).unwrap();
    let view = module.ui.as_ref().unwrap();
    assert_eq!(view.nodes.len(), 1101);
    assert_eq!(view.components[0].nodes.len(), 1101);
    assert_eq!(
        binary::decode(&binary::encode(&module).unwrap()).unwrap(),
        module
    );

    let mut oversized = module;
    // Retained templates may exceed the former fixed 8 MiB accounting threshold.
    let nodes = &mut oversized.ui.as_mut().unwrap().nodes;
    let child = nodes[1].clone();
    nodes.resize(FORMAT_COUNT, child);
    assert!(verifier::verify(&oversized).is_ok());
}

/// Independent component definitions are not limited by traversal depth.
#[test]
fn component_count_is_independent_of_dependency_depth() {
    let mut source = String::new();
    for i in 0..40 {
        source.push_str(&format!(
            "component C{i}() {{\n\tviewnml {{\n\t\t<testRoot/>\n\t}}\n}}\n"
        ));
    }
    source.push_str("component Main() {\n\tviewnml {\n\t\t<C39/>\n\t}\n}\n");
    let module = compiler::compile(&[&source], false, &[]).unwrap();
    assert_eq!(module.ui.as_ref().unwrap().components.len(), 40);
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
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

    // Force a traversal from the first declaration through 33 active components.
    let mut deep = String::new();
    for i in 0..32 {
        deep.push_str(&format!(
            "component C{i}() {{\n\tviewnml {{\n\t\t<C{}/>\n\t}}\n}}\n",
            i + 1
        ));
    }
    deep.push_str("component C32() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\ncomponent Main() {\n\tviewnml {\n\t\t<C0/>\n\t}\n}\n");
    assert!(compiler::compile(&[&deep], false, &[]).is_ok());
}

/// More than 256 total bindings and listeners are permitted across separate nodes.
#[test]
fn static_ui_members_share_admission_budget() {
    let registry = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let buttons = "<button on:click={inc}>x</button>".repeat(300);
    let source = format!("component Main() {{\n\tstate int n = 0;\n\tfn inc() {{\n\t\tn++;\n\t}}\n\tviewnml {{\n\t\t<column>{buttons}</column>\n\t}}\n}}\n");
    let module = compiler::compile_with_registry(&[&source], false, &[], &registry).unwrap();
    let view = module.ui.as_ref().unwrap();
    assert_eq!(
        view.nodes.iter().map(|n| n.bindings.len()).sum::<usize>(),
        300
    );
    assert_eq!(
        view.nodes.iter().map(|n| n.listeners.len()).sum::<usize>(),
        300
    );
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    let mut invalid = module;
    let node = &mut invalid.ui.as_mut().unwrap().nodes[1];
    let listener = node.listeners[0].clone();
    node.listeners.resize(ui::MAX_EVENTS + 1, listener);
    assert!(verifier::verify(&invalid)
        .unwrap_err()
        .contains("UI member limit"));
}

/// The former metadata item count is not a module-vector limit.
#[test]
fn module_metadata_uses_format_count() {
    let mut source = String::new();
    for i in 0..=1024 {
        source.push_str(&format!("export fn F{i}() int {{\n\treturn {i};\n}}\n"));
    }
    let mut m = compiler::compile_named(
        &[&source],
        true,
        Some("demo/large"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    assert_eq!(m.functions.len(), 1024 + 1);
    m.dependencies.push("demo/dependency".into());
    m.dependency_versions
        .insert("demo/dependency".into(), LibraryVersion::INITIAL);
    for i in 0..=1024 {
        let name = format!("F{i}");
        let signature = Signature {
            args: vec![],
            result: Some(Type::Int),
        };
        m.imports.push(Import {
            id: Id::symbol("test_import", &name),
            target: Id::symbol("function", &name),
            asynchronous: false,
            alias: "demo/dependency".into(),
            symbol: name.clone(),
            symbol_version: Some(SymbolVersion::INITIAL),
            signature: signature.clone(),
        });
        m.hosts.push(HostFunction {
            id: nexa::contracts::function_id("demo/host", &name),
            alias: "demo/host".into(),
            name: name.clone(),
            signature,
        });
        let contract = |path| type_exports::TypeExport {
            name: name.clone(),
            version: SymbolVersion::INITIAL,
            default: true,
            ty: Type::Struct(
                type_exports::nominal(path, &name),
                vec![("value".into(), Type::Int)].into(),
            ),
            interface: false,
            methods: vec![],
        };
        m.type_exports.push(contract("demo/large"));
        m.type_imports.push(type_exports::TypeImport {
            path: "demo/dependency".into(),
            contract: contract("demo/dependency"),
        });
    }
    let bytes = binary::encode(&m).unwrap();
    let mut expected = m.clone();
    expected.language = Language::PlusPlus;
    assert_eq!(binary::decode(&bytes).unwrap(), expected);
    // Reject a count that cannot be represented, even before validating entries.
    let f = m.functions[0].clone();
    m.functions.resize(FORMAT_COUNT + 1, f);
    assert!(verifier::verify(&m)
        .unwrap_err()
        .contains("module item limit"));
}

/// Valid NXBC larger than the former file limit round-trips and links.
#[test]
fn binary_and_linked_bytes_use_available_memory() {
    let text = "x".repeat(MAX_TEXT);
    let mut source = String::new();
    for i in 0..130 {
        source.push_str(&format!(
            "export fn F{i}() string {{\n\treturn \"{text}\";\n}}\n"
        ));
    }
    let m = compiler::compile_named(
        &[&source],
        true,
        Some("fixture"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    let bytes = binary::encode(&m).unwrap();
    assert!(bytes.len() > (8 * 1024 * 1024));
    let mut expected = m.clone();
    expected.language = Language::PlusPlus;
    assert_eq!(binary::decode(&bytes).unwrap(), expected);
    let libs = (0..4)
        .map(|i| {
            let identity = format!("demo/lib{i}");
            let mut named = m.clone();
            named.identity = Some(identity.clone());
            (identity, binary::encode(&named).unwrap())
        })
        .collect::<Vec<_>>();
    let app = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &libs,
    )
    .unwrap();
    assert!(Program::link(&binary::encode(&app).unwrap(), &libs).is_ok());
}

#[test]
fn identifiers_and_paths_follow_wire_profile() {
    assert!(valid_name(&"A".repeat(129)));
    assert!(valid_name(&"A".repeat(u16::MAX as usize)));
    assert!(!valid_name(&"A".repeat(u16::MAX as usize + 1)));
    assert!(valid_import_path(&"A".repeat(65_535)));
    assert!(!valid_import_path(&"A".repeat(65_536)));
}

/// Closed-world interfaces accept more than sixteen concrete implementations.
#[test]
fn interface_variant_count_follows_u16_format() {
    let mut source = String::from("interface Reader {\n\tRead() int;\n}\n");
    for i in 0..20 {
        source.push_str(&format!(
            "struct Meter{i} {{\n\tint count;\n}}\nfn Meter{i}::Read(self) int {{\n\treturn self.count;\n}}\n"
        ));
    }
    source.push_str("export fn Evaluate() int {\n\treturn 42;\n}\n");
    let module = compiler::compile_named(
        &[&source],
        true,
        Some("fixture"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    let bytes = binary::encode(&module).unwrap();
    let mut expected = module.clone();
    expected.language = Language::PlusPlus;
    assert_eq!(binary::decode(&bytes).unwrap(), expected);
}

/// The lifetime allowance spans distinct entries and is independent of task quanta.
#[test]
fn shared_fuel_across_entries() {
    let mut m = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    m.functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .code = vec![Op::Const(Value::Int(42)), Op::Return];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.shared_fuel_remaining(), None);
    vm.set_shared_fuel_budget(Some(3));
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    assert_eq!(vm.shared_fuel_remaining(), Some(1));
    assert!(vm
        .invoke("Evaluate", &[])
        .unwrap_err()
        .contains("shared instruction budget exhausted"));
    assert_eq!(vm.shared_fuel_remaining(), Some(0));
    assert!(vm.invoke("Evaluate", &[]).is_err());
    vm.set_shared_fuel_budget(Some(2));
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    vm.set_shared_fuel_budget(None);
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

/// Quantum replenishment and cancellation cannot refund instructions already attempted.
#[test]
fn shared_fuel_across_pause_and_cancel() {
    use nexa::vm::Execution;
    let mut m = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code = vec![Op::Const(Value::Int(42)), Op::Return];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(
        Program::link(&bytes, &[]).unwrap(),
        Limits {
            fuel: 1,
            ..Limits::default()
        },
    )
    .unwrap();
    let id = Id::symbol("function", "Evaluate");
    vm.set_shared_fuel_budget(Some(3));
    assert_eq!(vm.start(id, &[]).unwrap(), Execution::Paused);
    assert_eq!(vm.shared_fuel_remaining(), Some(2));
    vm.stop_execution().unwrap();
    assert_eq!(vm.shared_fuel_remaining(), Some(2));
    assert_eq!(vm.start(id, &[]).unwrap(), Execution::Paused);
    assert_eq!(
        vm.resume_execution().unwrap(),
        Execution::Completed(Some(Value::Int(42)))
    );
    assert_eq!(vm.shared_fuel_remaining(), Some(0));
    assert!(vm
        .start(id, &[])
        .unwrap_err()
        .contains("shared instruction budget exhausted"));
}

/// A failed turn restores state, not the shared instruction allowance.
#[test]
fn shared_fuel_exhaustion_rolls_back_without_refund() {
    let mut m = compiler::compile(&["state int n = 2;\nexport fn Evaluate() int {\n\tn = 9;\n\treturn n;\n}\nexport fn Read() int {\n\treturn n;\n}\n"], false, &[]).unwrap();
    m.functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .code = vec![
        Op::Const(Value::Int(9)),
        Op::StoreState(0),
        Op::LoadState(0),
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.set_shared_fuel_budget(Some(2));
    assert!(vm
        .invoke("Evaluate", &[])
        .unwrap_err()
        .contains("shared instruction budget exhausted"));
    assert_eq!(vm.shared_fuel_remaining(), Some(0));
    vm.set_shared_fuel_budget(None);
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(2)));
}

/// Paused execution retains a separate rollback root and live stack. Dropping
/// the paused task must release its accounting without altering state or fuel.
#[test]
fn shared_memory_counts_paused_tasks_and_rollback_roots() {
    use nexa::vm::Execution;
    let mut m = compiler::compile(
        &["state int n = 2;\nexport fn Evaluate() int {\n\treturn n;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.code = vec![Op::LoadState(0), Op::Return];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(
        Program::link(&bytes, &[]).unwrap(),
        Limits {
            fuel: 1,
            ..Limits::default()
        },
    )
    .unwrap();
    let initial = vm.shared_memory_used().unwrap();
    assert!(initial >= 64);
    assert_eq!(
        vm.start(Id::symbol("function", "Evaluate"), &[]).unwrap(),
        Execution::Paused
    );
    assert!(vm.shared_memory_used().unwrap() >= initial + 2 * 64);
    vm.stop_execution().unwrap();
    assert_eq!(vm.shared_memory_used().unwrap(), initial);
}

/// The optional shared cap includes the active stack, before it can discard a
/// large operand or publish a changed state. Fuel spent on the failed turn stays spent.
#[test]
fn shared_memory_admission_rolls_back_active_task() {
    let mut m = compiler::compile(&["state int n = 2;\nexport fn Evaluate() int {\n\tn = 9;\n\treturn n;\n}\nexport fn Read() int {\n\treturn n;\n}\n"], false, &[]).unwrap();
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    f.locals.clear();
    f.code = vec![
        Op::Const(Value::Int(9)),
        Op::StoreState(0),
        Op::Const(Value::text(&"x".repeat(4096)).unwrap()),
        Op::Pop,
        Op::LoadState(0),
        Op::Return,
    ];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    let initial = vm.shared_memory_used().unwrap();
    assert_eq!(vm.shared_memory_budget(), None);
    vm.set_shared_memory_budget(Some(initial + 512)).unwrap();
    vm.set_shared_fuel_budget(Some(100));
    assert!(vm
        .invoke("Evaluate", &[])
        .unwrap_err()
        .contains("shared logical memory budget exceeded"));
    assert_eq!(vm.shared_fuel_remaining(), Some(97));
    assert_eq!(vm.shared_memory_used().unwrap(), initial);
    assert_eq!(vm.shared_memory_budget(), Some(initial + 512));
    vm.set_shared_memory_budget(None).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(2)));
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(9)));
}

/// Installing a lower cap must not discard a paused task or replace the accepted policy.
#[test]
fn shared_memory_policy_changes_preserve_pending_execution() {
    use nexa::vm::Execution;
    let mut m = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 42;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    m.functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .code = vec![Op::Const(Value::Int(42)), Op::Return];
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(
        Program::link(&bytes, &[]).unwrap(),
        Limits {
            fuel: 1,
            ..Limits::default()
        },
    )
    .unwrap();
    let initial = vm.shared_memory_used().unwrap();
    let id = Id::symbol("function", "Evaluate");
    vm.set_shared_memory_budget(Some(initial + 4096)).unwrap();
    assert_eq!(vm.start(id, &[]).unwrap(), Execution::Paused);
    let paused = vm.shared_memory_used().unwrap();
    assert!(paused > initial);
    assert!(vm.set_shared_memory_budget(Some(paused - 1)).is_err());
    assert_eq!(vm.shared_memory_budget(), Some(initial + 4096));
    assert_eq!(vm.shared_memory_used().unwrap(), paused);
    assert_eq!(
        vm.resume_execution().unwrap(),
        Execution::Completed(Some(Value::Int(42)))
    );
    assert_eq!(vm.shared_memory_used().unwrap(), initial);
    vm.set_shared_memory_budget(Some(initial)).unwrap();
    assert!(vm
        .start(id, &[])
        .unwrap_err()
        .contains("shared logical memory budget exceeded"));
    assert_eq!(vm.shared_memory_used().unwrap(), initial);
}
