//! Textual assembly lowers to the existing independently verified NXBC format.
use nexa::{contracts::Registry, *};
use nexa_compiler::compiler::assembly;
fn assemble(s: &str) -> Result<Module> {
    assembly::compile(&[s], false, None, &[], &Registry::default(), None)
}
#[test]
fn assembly_arithmetic_roundtrip() {
    let source = r#"
        fn Main() -> void { Call Calculate; Pop; Return; }
        export fn Calculate() -> int locals(int) {
            Const 20; StoreLocal 0; LoadLocal 0; Const 22; Add int; Return;
        }
    "#;
    let m = assemble(source).unwrap();
    assert_eq!(m.execution.source_features, Some(features::SOURCE_ASSEMBLY));
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    #[cfg(feature = "runtime")]
    {
        let mut vm = vm::Vm::new(
            linker::Program::link(&bytes, &[]).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        assert_eq!(vm.invoke("Calculate", &[]).unwrap(), Some(Value::Int(42)));
        vm.disable_features(&["assembly".into()]).unwrap();
        assert!(vm
            .invoke("Calculate", &[])
            .unwrap_err()
            .contains("feature disabled by VM profile: assembly"));
    }
}
#[test]
fn assembly_all_system_opcodes_are_symbolic_and_verified() {
    let mut registry = Registry::default();
    let event = HostEvent {
        id: nexa::contracts::event_id("example/events", "Ready"),
        alias: "example/events".into(),
        name: "Ready".into(),
        args: vec![Type::Int],
    };
    registry.register_host_event(event).unwrap();
    let source = r#"
        registry {
            0x0001:0x0002 Connect@1.10 (string) -> int = NSI_CONNECT
            0x0001:0x0002 async Receive@2.0 (int) -> string = NSI_RECEIVE
            0x0001:0x0002 event Data@1.0 (int) = NSI_DATA
        }
        fn Main() -> void locals(NsiSubscription, HostSubscription) {
            Const "address"; CallNSI NSI_CONNECT; Pop;
            SubscribeNSI NSI_DATA, Handle; StoreLocal 0; LoadLocal 0; UnsubscribeNSI;
            SubscribeHost "example/events", Ready, Handle; StoreLocal 1; LoadLocal 1; UnsubscribeHost;
            Feature 0, "0000"; Pop;
            RestrictOpcode CallNSI, TRAP; RestrictOpcode Feature(0x0100), TRAP;
            Return;
        }
        async fn Receive(int) -> string { LoadLocal 0; AwaitNSI NSI_RECEIVE; Return; }
        fn Handle(int) -> void { Return; }
    "#;
    let m = assembly::compile(&[source], false, None, &[], &registry, None).unwrap();
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    let tags: std::collections::BTreeSet<_> = m
        .functions
        .iter()
        .flat_map(|f| f.code.iter().map(binary::opcode_tag))
        .collect();
    assert!((77..=84).all(|tag| tags.contains(&tag)));
    assert!(linker::Program::link_with_registry(&bytes, &[], &registry).is_err());
}
#[test]
fn assembly_rejects_malformed_or_unverified_code() {
    for body in [
        "Add int; Return;",
        "Const true; Return;",
        "Jump 99; Return;",
        "Feature 1, \"\"; Return;",
        "RestrictOpcode Missing, TRAP; Return;",
        "RestrictOpcode CallNSI, ALLOW; Return;",
        "UnsubscribeNSI; Return;",
        "Return",
    ] {
        assert!(
            assemble(&format!("fn Main() -> void {{ {body} }}")).is_err(),
            "accepted {body}"
        );
    }
}
#[test]
fn assembly_libraries_use_existing_exports_and_linker() {
    let registry = Registry::default();
    let lib = assembly::compile(
        &["export fn Answer() -> int { Const 42; Return; }"],
        true,
        Some("example/math"),
        &[],
        &registry,
        None,
    )
    .unwrap();
    let libs = vec![("example/math".into(), binary::encode(&lib).unwrap())];
    let app = assembly::compile(
        &["fn Main() -> void { CallImport \"example/math\", Answer; Pop; Return; }"],
        false,
        None,
        &libs,
        &registry,
        None,
    )
    .unwrap();
    linker::Program::link(&binary::encode(&app).unwrap(), &libs).unwrap();
}
#[test]
fn assembly_multifile_registry_and_verified_optional_feature() {
    let registry = Registry::default();
    let declarations = "registry { 0x1:0x2 Send@1.0 (int) -> void = SEND }";
    let body = r#"
        fn Main() -> void {
            Feature 0, "0001"; JumpFalse 3; Feature 256, "0102";
            Const 42; CallNSI SEND; Return;
        }
    "#;
    let m = assembly::compile(&[body, declarations], false, None, &[], &registry, None).unwrap();
    assert_eq!(binary::decode(&binary::encode(&m).unwrap()).unwrap(), m);
    assert!(assembly::compile(
        &[body, declarations, declarations],
        false,
        None,
        &[],
        &registry,
        None
    )
    .is_err());
}

#[test]
fn assembly_named_records_and_contexts_across_files() {
    let body = r#"
        fn Main() -> void { Return; }
        fn Read(Counter) -> int { LoadLocal 0; ContextLoad 0; Field 0; Return; }
        export fn Evaluate() -> int locals(Counter) {
            Const 42; Make Pair, 1; ContextCreate Counter; StoreLocal 0;
            LoadLocal 0; CallContext Read; Return;
        }
        export fn Indirect() -> int {
            Const 42; Make Pair, 1; ContextCreate Counter;
            ContextFunctionRef Read; CallIndirect; Return;
        }
    "#;
    let declarations = r#"
        context Counter@1.10 {
            slot value Pair private private;
            member public Read;
        }
        type Pair struct { first int; }
    "#;
    let m = assembly::compile(
        &[body, declarations],
        false,
        None,
        &[],
        &Registry::default(),
        None,
    )
    .unwrap();
    assert_eq!(
        m.execution.contexts[0].version,
        SymbolVersion {
            major: 1,
            minor: 10
        }
    );
    assert_eq!(
        m.execution.contexts[0].slots[0].read,
        execution::Visibility::Private
    );
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    #[cfg(feature = "runtime")]
    {
        let mut vm = vm::Vm::new(
            linker::Program::link(&bytes, &[]).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
        assert_eq!(vm.invoke("Indirect", &[]).unwrap(), Some(Value::Int(42)));
    }
}

#[test]
fn assembly_vstack_declaration_and_instructions() {
    let m = assemble(
        r#"
        vstack Worker@2.0 { entry Work; }
        fn Main() -> void { Return; }
        async fn Work() -> void { VStackYield; Return; }
        export async fn Evaluate() -> int locals(Worker) {
            VStackCreate Worker; StoreLocal 0;
            LoadLocal 0; Const -1; Const -1; VStackSetBudget;
            LoadLocal 0; VStackStart;
            LoadLocal 0; VStackStatus; Pop;
            LoadLocal 0; VStackSuspend;
            LoadLocal 0; VStackResume;
            LoadLocal 0; VStackJoin;
            LoadLocal 0; VStackCancel;
            Const 42; Return;
        }
    "#,
    )
    .unwrap();
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    #[cfg(feature = "runtime")]
    {
        let mut vm = vm::Vm::new(
            linker::Program::link(&bytes, &[]).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        let id = Id::symbol("function", "Evaluate");
        assert_eq!(vm.start(id, &[]).unwrap(), vm::Execution::AwaitingStack);
        assert_eq!(vm.poll().unwrap(), Some(vm::Execution::Completed(None)));
        assert_eq!(vm.poll().unwrap(), Some(vm::Execution::Completed(None)));
        assert_eq!(
            vm.poll().unwrap(),
            Some(vm::Execution::Completed(Some(Value::Int(42))))
        );
    }
}

#[test]
fn assembly_execution_declarations_fail_closed() {
    for source in [
        "struct A { a A; } fn Main() -> void { Return; }",
        "struct A { x int; x bool; } fn Main() -> void { Return; }",
        "struct A { x Missing; } fn Main() -> void { Return; }",
        "context A {} vstack A { entry Work; } fn Work() -> void { Return; } fn Main() -> void { Return; }",
        "vstack W {} fn Main() -> void { Return; }",
        "vstack W { entry Missing; } fn Main() -> void { Return; }",
        "vstack W { entry Work; entry Work; } fn Work() -> void { Return; } fn Main() -> void { Return; }",
        "context C { slot x int private private; } fn Main() -> void { Const 1; ContextCreate C; ContextLoad 0; Pop; Return; }",
        "context C { member public Read; } fn Read(int) -> void { Return; } fn Main() -> void { Return; }",
        "vstack W { entry Work; } fn Work() -> void { Return; } fn Main() -> void { Call Work; Return; }",
        "fn Main() -> void { VStackCreate Missing; Pop; Return; }",
    ] {
        assert!(assemble(source).is_err(), "accepted {source}");
    }
}

#[test]
fn assembly_public_generic_records_and_imports() {
    let registry = Registry::default();
    let lib = assembly::compile(
        &[r#"
        export type Box[T numeric] struct { value T; }
        export struct Pair { first int; second int; }
        export fn Sum(Pair) -> int { LoadLocal 0; Field 0; LoadLocal 0; Field 1; Add int; Return; }
        export fn Read(Box[int]) -> int { LoadLocal 0; Field 0; Return; }
    "#],
        true,
        Some("demo/records"),
        &[],
        &registry,
        None,
    )
    .unwrap();
    let libs = vec![("demo/records".into(), binary::encode(&lib).unwrap())];
    let app = assembly::compile(
        &[r#"
        import records "demo/records";
        fn Main() -> void { Return; }
        export fn Evaluate() -> int {
            Const 20; Const 22; Make records.Pair, 2; CallImport "demo/records", Sum;
            Make records.Box[int], 1; CallImport "demo/records", Read; Return;
        }
    "#],
        false,
        None,
        &libs,
        &registry,
        None,
    )
    .unwrap();
    assert_eq!(app.type_imports.len(), 2);
    let bytes = binary::encode(&app).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), app);
    linker::Program::check_links(&bytes, &libs).unwrap();
    #[cfg(feature = "runtime")]
    {
        let mut vm = vm::Vm::new(
            linker::Program::link(&bytes, &libs).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    }
    assert!(assembly::compile(&[r#"import records "demo/records"; fn Main() -> void { Const true; Make records.Box[bool], 1; Pop; Return; }"#], false, None, &libs, &registry, None).is_err());
    assert!(assemble("export struct Pair { first int; } fn Main() -> void { Return; }").is_err());
    assert!(
        assemble("struct Box[T any] { value Missing; } fn Main() -> void { Return; }").is_err()
    );
}

#[test]
fn assembly_imported_execution_descriptors_preserve_visibility() {
    let registry = Registry::default();
    let lib = assembly::compile(
        &[r#"
        context Counter@1.2 { slot value int private private; member public Read; }
        fn Read(Counter) -> int { LoadLocal 0; ContextLoad 0; Return; }
        export fn Create() -> Counter { Const 42; ContextCreate Counter; Return; }
    "#],
        true,
        Some("demo/contexts"),
        &[],
        &registry,
        None,
    )
    .unwrap();
    let libs = vec![("demo/contexts".into(), binary::encode(&lib).unwrap())];
    let app = assembly::compile(
        &[r#"
        import contexts "demo/contexts";
        fn Main() -> void { Return; }
        export fn Evaluate() -> int locals(contexts.Counter) {
            CallImport "demo/contexts", Create; StoreLocal 0;
            LoadLocal 0; CallContext Read; Return;
        }
    "#],
        false,
        None,
        &libs,
        &registry,
        None,
    )
    .unwrap();
    assert_eq!(
        app.execution.imports,
        execution::descriptor_exports(&lib).unwrap()
    );
    let bytes = binary::encode(&app).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), app);
    linker::Program::check_links(&bytes, &libs).unwrap();
    #[cfg(feature = "runtime")]
    {
        let mut vm = vm::Vm::new(
            linker::Program::link(&bytes, &libs).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    }
    assert!(assembly::compile(
        &[r#"
        import contexts "demo/contexts";
        fn Main() -> void { CallImport "demo/contexts", Create; ContextLoad 0; Pop; Return; }
    "#],
        false,
        None,
        &libs,
        &registry,
        None
    )
    .is_err());
    assert!(assemble(r#"import missing "demo/missing"; fn Main() -> void { Return; }"#).is_err());
}

#[test]
fn assembly_callable_types_and_typed_state() {
    let m = assemble(r#"
        struct Pair { first int; second int; }
        state Values Pair = Pair(20, 22);
        state Small byte = 7;
        state Old = 42;
        fn Main() -> void { Return; }
        fn Sum(Pair) -> int { LoadLocal 0; Field 0; LoadLocal 0; Field 1; Add int; Return; }
        fn Apply(callable(Pair) -> int, Pair) -> int { LoadLocal 0; LoadLocal 1; CallIndirect; Return; }
        async fn Later() -> int { Const 42; Return; }
        export async fn AwaitResult() -> int locals(async callable() -> int) {
            FunctionRef Later; StoreLocal 0; LoadLocal 0; AwaitIndirect; Return;
        }
        export fn Evaluate() -> int locals(callable(Pair) -> int) {
            FunctionRef Sum; StoreLocal 0; LoadLocal 0; LoadState 0; Call Apply; Return;
        }
    "#).unwrap();
    assert_eq!(m.states[1].initial, Value::Byte(7));
    assert_eq!(m.states[2].initial, Value::Int(42));
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    #[cfg(feature = "runtime")]
    {
        let mut vm = vm::Vm::new(
            linker::Program::link(&bytes, &[]).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    }
    for source in [
        "state X int = true; fn Main() -> void { Return; }",
        "state X byte = 256; fn Main() -> void { Return; }",
        "state X int = Missing(); fn Main() -> void { Return; }",
        "fn Main() -> void locals(callable(Missing) -> int) { Return; }",
        "fn Work() -> int { Const 1; Return; } fn Main() -> void locals(async callable() -> int) { FunctionRef Work; StoreLocal 0; Return; }",
    ] {
        assert!(assemble(source).is_err(), "accepted {source}");
    }
}

#[test]
fn assembly_descriptor_versions_are_explicit_and_preserved() {
    let registry = Registry::default();
    let lib = assembly::compile(
        &[r#"
        context Counter@1.2 { slot value int private private; member public ReadOld; }
        context Counter@1.10 { slot value int private private; member public ReadNew; }
        fn ReadOld(Counter@1.2) -> int { LoadLocal 0; ContextLoad 0; Return; }
        fn ReadNew(Counter@1.10) -> int { LoadLocal 0; ContextLoad 0; Return; }
        export fn Old() -> Counter@1.2 { Const 20; ContextCreate Counter@1.2; Return; }
        export fn New() -> Counter@1.10 { Const 22; ContextCreate Counter@1.10; Return; }
    "#],
        true,
        Some("demo/versions"),
        &[],
        &registry,
        None,
    )
    .unwrap();
    assert_ne!(lib.execution.contexts[0].id, lib.execution.contexts[1].id);
    let libs = vec![("demo/versions".into(), binary::encode(&lib).unwrap())];
    let m = assembly::compile(
        &[r#"
        import versions "demo/versions";
        fn Main() -> void { Return; }
        export fn Evaluate() -> int locals(versions.Counter@1.2, versions.Counter@1.10) {
            CallImport "demo/versions", Old; StoreLocal 0;
            CallImport "demo/versions", New; StoreLocal 1;
            LoadLocal 0; CallContext ReadOld; LoadLocal 1; CallContext ReadNew; Add int; Return;
        }
    "#],
        false,
        None,
        &libs,
        &registry,
        None,
    )
    .unwrap();
    assert_eq!(m.execution.imports.len(), 2);
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    linker::Program::check_links(&bytes, &libs).unwrap();
    #[cfg(feature = "runtime")]
    {
        let mut vm = vm::Vm::new(
            linker::Program::link(&bytes, &libs).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    }
    assert!(assembly::compile(&[r#"import versions "demo/versions"; fn Main() -> void locals(versions.Counter) { Return; }"#], false, None, &libs, &registry, None).is_err());
    assert!(assemble(
        "context C@1.0 {} context C@1.1 {} fn Main() -> void { ContextCreate C; Pop; Return; }"
    )
    .is_err());
    assert!(assemble("context C@1.0 {} context C@1.0 {} fn Main() -> void { Return; }").is_err());
    assert!(assemble("vstack W@1.0 { entry A; } vstack W@1.1 { entry B; } async fn A() -> void { Return; } async fn B() -> void { Return; } fn Main() -> void { VStackCreate W@1.1; Pop; Return; }").is_ok());
}

#[test]
fn assembly_imported_interface_dispatch_uses_existing_contract() {
    let registry = Registry::default();
    let lib = nexa_compiler::compiler::compile_named_for_language(
        &[r#"export struct Meter {
	int value;
}
export fn Meter::Read(self, int extra) int {
	return self.value + extra;
}
export interface Reader {
	Read(int extra) int;
}
export fn MakeReader() Reader {
	return Reader(Meter(20));
}
"#],
        true,
        Some("demo/readers"),
        &[],
        &registry,
        Language::PlusPlus,
    )
    .unwrap();
    let libs = vec![("demo/readers".into(), binary::encode(&lib).unwrap())];
    let app = assembly::compile(
        &[r#"
        import readers "demo/readers";
        fn Main() -> void { Return; }
        export fn Evaluate() -> int locals(readers.Reader) {
            CallImport "demo/readers", MakeReader; StoreLocal 0;
            LoadLocal 0; Const 22; CallImport "demo/readers", Reader.Read; Return;
        }
        export fn Indirect() -> int {
            FunctionRefImport "demo/readers", Reader.Read;
            CallImport "demo/readers", MakeReader; Const 22; CallIndirect; Return;
        }
    "#],
        false,
        None,
        &libs,
        &registry,
        None,
    )
    .unwrap();
    let contract = lib
        .type_exports
        .iter()
        .find(|c| c.name == "Reader")
        .unwrap();
    assert!(app
        .type_imports
        .iter()
        .any(|i| i.path == "demo/readers" && &i.contract == contract));
    let dispatcher = lib
        .function_exports
        .iter()
        .find(|f| {
            f.name.starts_with("_nexa_method_") && f.signature.args.first() == Some(&contract.ty)
        })
        .unwrap();
    assert!(app
        .imports
        .iter()
        .any(|i| i.symbol == dispatcher.name && i.signature == dispatcher.signature));
    let bytes = binary::encode(&app).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), app);
    linker::Program::check_links(&bytes, &libs).unwrap();
    #[cfg(feature = "runtime")]
    {
        let mut vm = vm::Vm::new(
            linker::Program::link(&bytes, &libs).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
        assert_eq!(vm.invoke("Indirect", &[]).unwrap(), Some(Value::Int(42)));
    }
    for body in [
        "CallImport \"demo/readers\", MakeReader; Const 22; CallImport \"demo/readers\", Reader.Missing; Pop; Return;",
        "CallImport \"demo/readers\", MakeReader; Const true; CallImport \"demo/readers\", Reader.Read; Pop; Return;",
        "Const 20; Make readers.Meter, 1; Const 22; CallImport \"demo/readers\", Reader.Read; Pop; Return;",
        "Const 20; Make readers.Meter, 1; Const 22; CallImport \"demo/readers\", Meter.Read; Pop; Return;",
    ] {
        let source = format!("import readers \"demo/readers\"; fn Main() -> void {{ {body} }}");
        assert!(assembly::compile(&[&source], false, None, &libs, &registry, None).is_err(), "accepted {body}");
    }
    assert!(assembly::compile(
        &[r#"
        fn Main() -> void {
            CallImport "demo/readers", MakeReader; Const 22;
            CallImport "demo/readers", Reader.Read; Pop; Return;
        }
    "#],
        false,
        None,
        &libs,
        &registry,
        None
    )
    .is_err());
}

#[test]
fn assembly_requires_matching_opcode_types() {
    let source = "struct Pair { value int; } fn Main() -> void { Return; } export fn Equal(Pair, Pair) -> bool { LoadLocal 0; LoadLocal 1; Eq Pair; Return; }";
    let module = assemble(source).unwrap();
    let f = module.functions.iter().find(|f| f.name == "Equal").unwrap();
    assert_eq!(f.code[2], Op::Eq(f.signature.args[0].clone()));
    assert_eq!(
        binary::decode(&binary::encode(&module).unwrap()).unwrap(),
        module
    );
    for op in ["Add", "Add bool", "Add float64", "Neg byte"] {
        let source = format!("fn Main() -> void {{ Return; }} export fn Bad() -> int {{ Const 1; Const 2; {op}; Return; }}");
        assert!(assemble(&source).is_err(), "accepted {op}");
    }
}

/// Checks that the smallest `int` can be written as a constant operand, while its magnitude
/// without a minus sign stays out of range.
#[test]
fn assembly_smallest_int_constant() {
    let source = "fn Main() -> void { Return; }\nexport fn Smallest() -> int { Const -9223372036854775808; Return; }\n";
    let bytes = binary::encode(&assemble(source).unwrap()).unwrap();
    let mut vm = nexa::vm::Vm::new(
        nexa::linker::Program::link(&bytes, &[]).unwrap(),
        nexa::vm::Limits::default(),
    )
    .unwrap();
    assert_eq!(
        vm.invoke("Smallest", &[]).unwrap(),
        Some(Value::Int(i64::MIN))
    );
    for operand in ["9223372036854775808", "-9223372036854775809"] {
        let source = format!("fn Main() -> void {{ Const {operand}; Return; }}\n");
        let error = assemble(&source).unwrap_err();
        assert!(error.contains("out of range"), "{operand}: {error}");
    }
}
#[test]
fn assembly_libraries_set_export_versions() {
    let registry = Registry::default();
    let library = |source: &str| {
        assembly::compile(&[source], true, Some("example/math"), &[], &registry, None)
    };
    let lib = library(
        "[version 1.0]\nexport fn Add(int, int) -> int { LoadLocal 0; LoadLocal 1; Add int; Return; }\n[version Add@2.0 default]\nexport fn AddV2(int, int) -> int { LoadLocal 0; LoadLocal 1; Add int; Return; }\nexport fn Other() -> int { Const 1; Return; }\n",
    )
    .unwrap();
    let mut exports: Vec<_> = lib
        .function_exports
        .iter()
        .map(|e| (e.name.clone(), e.version.major, e.version.minor, e.default))
        .collect();
    exports.sort();
    assert_eq!(
        exports,
        [
            ("Add".to_string(), 1, 0, false),
            ("Add".to_string(), 2, 0, true),
            ("Other".to_string(), 1, 0, true),
        ]
    );
    let error = library("[version 2.0]\nexport struct Point { x int; }\n").unwrap_err();
    assert!(error.contains("above exported functions"), "{error}");
    let error = assembly::compile(
        &["[version 2.0]\nexport fn Main() -> void { Return; }\n"],
        false,
        None,
        &[],
        &registry,
        None,
    )
    .unwrap_err();
    assert!(error.contains("only valid in libraries"), "{error}");
}
