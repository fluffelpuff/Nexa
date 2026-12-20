//! Struct event declarations are typed metadata, not record fields or module events.
use nexa::{
    binary, contracts,
    linker::Program,
    verifier,
    vm::{Limits, Vm},
    Language, Module, Type, Value,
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

const DECLARATIONS: &str = "struct Connection {\n\tint value;\n\tevent Connected();\n\texport event DataReceived(string data);\n}\nfn Main() {}\n";

#[test]
fn struct_events_are_typed_and_roundtrip_without_module_events() {
    let module = compile(DECLARATIONS).unwrap();
    assert!(module.execution.events.is_empty());
    let groups = &module.execution.struct_events;
    assert_eq!(groups.len(), 1);
    assert_eq!(
        groups[0].owner,
        Type::Struct(
            "Connection".into(),
            vec![("value".into(), Type::Int)].into()
        )
    );
    assert_eq!(groups[0].events.len(), 2);
    assert_eq!(groups[0].events[0].name, "Connected");
    assert!(groups[0].events[0].args.is_empty());
    assert!(!groups[0].events[0].exported);
    assert_eq!(groups[0].events[1].name, "DataReceived");
    assert_eq!(groups[0].events[1].args, vec![Type::String]);
    assert!(groups[0].events[1].exported);
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    assert!(Program::link(&bytes, &[]).is_ok());
}

#[test]
fn struct_event_declarations_do_not_change_fields_or_value_semantics() {
    let body = "export fn Read() int {\n\tConnection a = Connection(20);\n\tConnection b = a;\n\tb.value = 42;\n\treturn a.value + b.value;\n}\n";
    let source = format!("{DECLARATIONS}{body}");
    let plain = format!("struct Connection {{\n\tint value;\n}}\nfn Main() {{}}\n{body}");
    let module = compile(&source).unwrap();
    let ordinary = compile(&plain).unwrap();
    assert_eq!(module.functions, ordinary.functions);
    assert_eq!(module.states, ordinary.states);
    let mut vm = Vm::new(
        Program::link(&binary::encode(&module).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(62)));
}

#[test]
fn struct_and_module_events_with_the_same_name_are_distinct() {
    let source =
        format!("{DECLARATIONS}event Connected();\nexport fn Send() {{\n\temit Connected();\n}}\n");
    let module = compile(&source).unwrap();
    assert_eq!(module.execution.events.len(), 1);
    assert_eq!(module.execution.struct_events.len(), 1);
    assert_eq!(
        binary::decode(&binary::encode(&module).unwrap()).unwrap(),
        module
    );
    let wrong = format!("{DECLARATIONS}export fn Send() {{\n\temit DataReceived(\"data\");\n}}\n");
    assert!(compile(&wrong).is_err());
}

#[test]
fn invalid_struct_event_declarations_fail_closed() {
    for (fields, message) in [
        (
            "\tevent Changed();\n\tevent Changed();\n",
            "duplicate struct event",
        ),
        (
            "\tevent Changed(int value, int value);\n",
            "duplicate struct event parameter",
        ),
        (
            "\tint Changed;\n\tevent Changed();\n",
            "struct event conflicts with a data field",
        ),
        (
            "\tevent Changed();\n\tint Changed;\n",
            "struct event conflicts with a data field",
        ),
        (
            "\tonevent Changed() {}\n",
            "only event declarations without handlers",
        ),
        (
            "\texport onevent Changed() {}\n",
            "only event declarations without handlers",
        ),
        (
            "\tasync onevent Changed() {}\n",
            "only event declarations without handlers",
        ),
        ("\tevent Changed(Missing value);\n", "unknown type Missing"),
    ] {
        let source = format!("struct Connection {{\n{fields}}}\nfn Main() {{}}\n");
        let error = compile(&source).unwrap_err();
        assert!(error.contains(message), "{source}: {error}");
    }
    assert!(compile("struct Connection {\n\tevent Changed() {}\n}\nfn Main() {}\n").is_err());
}

#[test]
fn forged_struct_event_metadata_is_rejected_by_verifier() {
    let module = compile(DECLARATIONS).unwrap();
    let mut forged = module.clone();
    forged.execution.struct_events[0].owner = Type::Int;
    assert!(verifier::verify(&forged).is_err());
    let mut forged = module.clone();
    let group = forged.execution.struct_events[0].clone();
    forged.execution.struct_events.push(group);
    assert!(verifier::verify(&forged).is_err());
    let mut forged = module.clone();
    let duplicate = forged.execution.struct_events[0].events[0].clone();
    forged.execution.struct_events[0].events.push(duplicate);
    assert!(verifier::verify(&forged).is_err());
    let mut forged = module.clone();
    forged.execution.struct_events[0].events[0].name = "value".into();
    assert!(verifier::verify(&forged).is_err());
    let mut forged = module;
    forged.execution.struct_events[0].events.clear();
    assert!(verifier::verify(&forged).is_err());
}

#[test]
fn exported_struct_event_contracts_are_preserved_in_library() {
    let source = "export struct Connection {\n\tint value;\n\texport event Changed(int value);\n\tevent Hidden();\n}\n";
    let module = compiler::compile_named_for_language(
        &[source],
        true,
        Some("demo/connection"),
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap();
    let group = &module.execution.struct_events[0];
    assert_eq!(group.owner, module.type_exports[0].ty);
    assert!(group.events[0].exported);
    assert!(!group.events[1].exported);
    assert_eq!(
        binary::decode(&binary::encode(&module).unwrap()).unwrap(),
        module
    );
    let mut forged = module.clone();
    let Type::Struct(name, _) = group.owner.clone() else {
        panic!("expected struct");
    };
    forged.execution.struct_events[0].owner = Type::Struct(name, vec![].into());
    assert!(verifier::verify(&forged).is_err());
}

#[test]
fn internal_instance_reference_cannot_be_forged_in_guest_code() {
    use nexa::ReferenceType;
    use std::sync::Arc;
    let mut module = compile(DECLARATIONS).unwrap();
    let owner = module.execution.struct_events[0].owner.clone();
    let internal = Type::Reference(ReferenceType::StructInstance(Arc::new(owner)));
    let main = module
        .functions
        .iter_mut()
        .find(|f| f.name == "Main")
        .unwrap();
    main.locals.push(internal);
    assert!(verifier::verify(&module)
        .unwrap_err()
        .contains("struct instance references are not yet available in bytecode"));
    assert!(binary::encode(&module).is_err());
}

#[test]
fn nxsharp_uses_the_same_struct_event_declarations() {
    let source = "struct Connection {\n\tevent Changed(int value);\n}\ncomponent Main() {\n\tviewnml {\n\t\t<Column />\n\t}\n}\n";
    let registry = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let module = compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &[],
        &registry,
        Language::Sharp,
    )
    .unwrap();
    assert_eq!(
        module.execution.struct_events[0].events[0].args,
        vec![Type::Int]
    );
    assert_eq!(
        binary::decode(&binary::encode(&module).unwrap()).unwrap(),
        module
    );
}

fn instance_vm(source: &str) -> Vm {
    let module = compile(source).unwrap();
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap()
}

#[test]
fn local_instance_handlers_are_isolated_and_ordered() {
    let mut vm = instance_vm(
        r#"state int seen = 0;
struct Connection {
	int value;
	event Changed(int value);
}
fn Main() {
	Connection a;
	Connection b;
	Connection unhandled;
	onevent a.Changed(int value) {
		seen = seen * 10 + value;
	}
	onevent a.Changed(int value) {
		seen = seen * 10 + value + 1;
	}
	onevent b.Changed(int value) {
		seen = seen * 10 + value;
	}
	emit unhandled.Changed(9);
	emit b.Changed(4);
	a.value = 2;
	emit a.Changed(a.value);
}
export fn Read() int {
	return seen;
}
"#,
    );
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    for _ in 0..3 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(423)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn method_emits_on_original_instance_and_copies_do_not_inherit_handlers() {
    let mut vm = instance_vm(
        r#"state int seen = 0;
state int values = 0;
struct Connection {
	int value;
	event Changed(int value);
}
fn Connection::Notify(self, int value) {
	self.value = value;
	emit self.Changed(self.value);
}
fn Main() {
	Connection a;
	onevent a.Changed(int value) {
		seen = seen * 10 + value;
	}
	Connection b = a;
	a.Notify(4);
	b.Notify(9);
	onevent b.Changed(int value) {
		seen = seen * 10 + value;
	}
	b.Notify(2);
	values = a.value * 10 + b.value;
}
export fn Read() int {
	return seen;
}
export fn Values() int {
	return values;
}
"#,
    );
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(vm.invoke("Values", &[]).unwrap(), Some(Value::Int(42)));
    for _ in 0..2 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn replacing_a_record_creates_an_independent_identity() {
    let mut vm = instance_vm(
        r#"state int seen = 0;
struct Connection {
	int value;
	event Changed(int value);
}
fn Main() {
	Connection a;
	Connection b;
	onevent a.Changed(int value) {
		seen = seen * 10 + value;
	}
	onevent b.Changed(int value) {
		seen = seen * 10 + value;
	}
	emit a.Changed(1);
	a = b;
	emit a.Changed(9);
	emit b.Changed(2);
}
export fn Read() int {
	return seen;
}
"#,
    );
    vm.invoke("Main", &[]).unwrap();
    for _ in 0..2 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(12)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn async_instance_handler_uses_existing_scheduler() {
    let mut vm = instance_vm(
        r#"state int seen = 0;
struct Connection {
	event Changed(int value);
}
async fn Step(int value) int {
	return value + 1;
}
fn Main() {
	Connection a;
	async onevent a.Changed(int value) {
		int next = await Step(value);
		seen = next;
	}
	emit a.Changed(41);
}
export fn Read() int {
	return seen;
}
"#,
    );
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(
        vm.poll().unwrap(),
        Some(nexa::vm::Execution::Completed(None))
    );
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn invalid_instance_source_is_rejected() {
    let prefix = "struct Connection {\n\tevent Changed(int value);\n}\n";
    for body in [
        "\tConnection a;\n\temit a.Missing(1);\n",
        "\tConnection a;\n\temit a.Changed(true);\n",
        "\tConnection a;\n\tonevent a.Changed(string value) {}\n",
        "\tConnection a;\n\tint local = 1;\n\tonevent a.Changed(int value) {\n\t\tint result = local + value;\n\t}\n",
        "\tint a = 1;\n\temit a.Changed(1);\n",
    ] {
        let source = format!("{prefix}fn Main() {{\n{body}}}\n");
        assert!(compile(&source).is_err(), "accepted invalid instance source: {source}");
    }
}

const INSTANCE_BYTECODE_SOURCE: &str = "struct Connection {\n\tevent Changed(int value);\n}\nfn Main() {\n\tConnection a;\n\tonevent a.Changed(int value) {}\n\temit a.Changed(1);\n}\n";

#[test]
fn malformed_instance_operands_and_handlers_are_independently_rejected() {
    use nexa::{features, Op};
    let module = compile(INSTANCE_BYTECODE_SOURCE).unwrap();
    for id in [
        features::STRUCT_INSTANCE_CREATE,
        features::STRUCT_INSTANCE_SUBSCRIBE,
        features::STRUCT_INSTANCE_EMIT,
    ] {
        let mut forged = module.clone();
        let main = forged
            .functions
            .iter_mut()
            .find(|f| f.name == "Main")
            .unwrap();
        let bytes = main
            .code
            .iter_mut()
            .find_map(|op| match op {
                Op::Feature(tag, bytes) if *tag == id => Some(bytes),
                _ => None,
            })
            .unwrap();
        bytes.pop();
        assert!(verifier::verify(&forged).is_err());
    }
    let mut forged = module.clone();
    let main = forged
        .functions
        .iter_mut()
        .find(|f| f.name == "Main")
        .unwrap();
    let bytes = main
        .code
        .iter_mut()
        .find_map(|op| match op {
            Op::Feature(tag, bytes) if *tag == features::STRUCT_INSTANCE_SUBSCRIBE => Some(bytes),
            _ => None,
        })
        .unwrap();
    bytes[4..].copy_from_slice(&nexa::Id::symbol("function", "Main").bytes());
    assert!(verifier::verify(&forged).is_err());
    let mut forged = module;
    let main = forged
        .functions
        .iter_mut()
        .find(|f| f.name == "Main")
        .unwrap();
    let bytes = main
        .code
        .iter_mut()
        .find_map(|op| match op {
            Op::Feature(tag, bytes) if *tag == features::STRUCT_INSTANCE_EMIT => Some(bytes),
            _ => None,
        })
        .unwrap();
    bytes[2..4].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(verifier::verify(&forged).is_err());
}

#[test]
fn struct_emit_respects_existing_emit_opcode_restriction() {
    let source = INSTANCE_BYTECODE_SOURCE.replace(
        "\temit a.Changed(1);",
        "\trestrictOpcode(51, TRAP);\n\temit a.Changed(1);",
    );
    let mut vm = instance_vm(&source);
    assert!(vm.invoke("Main", &[]).is_err());
    assert!(vm.poll().unwrap().is_none());
}

const CROSS_MODULE_PROVIDER: &str = r#"export struct Connection {
	int value;
	event Hidden(int value);
	export event Changed(int value);
}
export fn Connection::Notify(self, int value) {
	self.value = value;
	emit self.Hidden(value);
	emit self.Changed(value);
}
"#;

fn cross_module_library(source: &str) -> Vec<(String, Vec<u8>)> {
    let module = compiler::compile_named_for_language(
        &[source],
        true,
        Some("demo/connection"),
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap();
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    vec![("demo/connection".into(), bytes)]
}

fn cross_module_app(source: &str, libs: &[(String, Vec<u8>)]) -> nexa::Result<Module> {
    compiler::compile_named_for_language(
        &[source],
        false,
        None,
        libs,
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
}

const CROSS_MODULE_APP: &str = r#"@use connection "demo/connection"
state int seen = 0;
state int values = 0;
fn Main() {
	connection::Connection a;
	connection::Connection b;
	onevent a.Changed(int value) {
		seen = seen * 10 + value;
	}
	onevent b.Changed(int value) {
		seen = seen * 10 + value;
	}
	a.Notify(4);
	b.Notify(2);
	emit a.Changed(3);
	values = a.value * 10 + b.value;
}
export fn Read() int {
	return seen;
}
export fn Values() int {
	return values;
}
"#;

#[test]
fn imported_struct_events_and_exported_methods_share_instance_identity() {
    let libs = cross_module_library(CROSS_MODULE_PROVIDER);
    let app = cross_module_app(CROSS_MODULE_APP, &libs).unwrap();
    assert_eq!(app.execution.struct_events[0].events.len(), 1);
    assert_eq!(app.execution.struct_events[0].events[0].name, "Changed");
    let bytes = binary::encode(&app).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), app);
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(vm.invoke("Values", &[]).unwrap(), Some(Value::Int(42)));
    for _ in 0..3 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(423)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn private_imported_struct_events_are_not_accessible() {
    let libs = cross_module_library(CROSS_MODULE_PROVIDER);
    for body in [
        "\temit a.Hidden(1);\n",
        "\tonevent a.Hidden(int value) {}\n",
    ] {
        let source = format!("@use connection \"demo/connection\"\nfn Main() {{\n\tconnection::Connection a;\n{body}}}\n");
        assert!(cross_module_app(&source, &libs).is_err());
    }
}

#[test]
fn linker_rejects_forged_imported_event_visibility_and_signature() {
    let libs = cross_module_library(CROSS_MODULE_PROVIDER);
    let source = "@use connection \"demo/connection\"\nfn Main() {}\n";
    let module = cross_module_app(source, &libs).unwrap();
    let mut forged = module.clone();
    forged.execution.struct_events[0].events[0].name = "Hidden".into();
    assert!(Program::link(&binary::encode(&forged).unwrap(), &libs).is_err());
    let mut forged = module.clone();
    forged.execution.struct_events[0].events[0].args[0] = Type::Bool;
    assert!(Program::link(&binary::encode(&forged).unwrap(), &libs).is_err());
    let mut forged = module;
    forged.execution.struct_events[0].events[0].exported = false;
    assert!(verifier::verify(&forged).is_err());
}

#[test]
fn exported_method_can_emit_private_event_without_exporting_it() {
    let provider = r#"export struct Connection {
	int value;
	event Hidden(int value);
}
export fn Connection::Notify(self, int value) {
	self.value = value;
	emit self.Hidden(value);
}
"#;
    let libs = cross_module_library(provider);
    let source = r#"@use connection "demo/connection"
state int seen = 0;
fn Main() {
	connection::Connection a;
	a.Notify(42);
	seen = a.value;
}
export fn Read() int {
	return seen;
}
"#;
    let app = cross_module_app(source, &libs).unwrap();
    assert!(app.execution.struct_events[0].events.is_empty());
    let bytes = binary::encode(&app).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), app);
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn generic_struct_events_specialize_signatures_methods_and_identity() {
    let source = r#"state int seen = 0;
struct Container[T] {
	T value;
	event Changed(T value);
}
fn Container[T]::Set(self, T value) {
	self.value = value;
	emit self.Changed(value);
}
fn Main() {
	Container[int] a;
	Container[int] b;
	Container[string] c;
	onevent a.Changed(int value) {
		seen = seen * 10 + value;
	}
	onevent b.Changed(int value) {
		seen = seen * 10 + value;
	}
	onevent c.Changed(string value) {
		if value == "ok" {
			seen = seen * 10 + 3;
		}
	}
	a.Set(4);
	b.Set(2);
	c.Set("ok");
}
export fn Read() int {
	return seen;
}
"#;
    let module = compile(source).unwrap();
    let groups = &module.execution.struct_events;
    assert_eq!(groups.len(), 2);
    assert_ne!(groups[0].owner, groups[1].owner);
    for ty in [Type::Int, Type::String] {
        let group = groups
            .iter()
            .find(|g| g.events[0].args == vec![ty.clone()])
            .unwrap();
        let Type::Struct(_, fields) = &group.owner else {
            panic!("expected concrete owner");
        };
        assert_eq!(fields.as_ref(), &[("value".to_owned(), ty)]);
    }
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke("Main", &[]).unwrap();
    for _ in 0..3 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(423)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn generic_event_handlers_in_generic_functions_specialize_with_their_owner() {
    let mut vm = instance_vm(
        r#"state int calls = 0;
struct Container[T] {
	event Changed(T value);
}
fn Send[T](T value) {
	Container[T] item;
	onevent item.Changed(T payload) {
		calls = calls + 1;
	}
	emit item.Changed(value);
}
fn Main() {
	Send[int](42);
	Send[string]("test");
}
export fn Read() int {
	return calls;
}
"#,
    );
    vm.invoke("Main", &[]).unwrap();
    for _ in 0..2 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(2)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn generic_event_aggregate_arguments_keep_concrete_types() {
    let source = r#"struct Container[T] {
	event Changed(T[] values, ?T previous);
}
fn Main() {
	Container[int] item;
}
"#;
    let module = compile(source).unwrap();
    assert_eq!(
        module.execution.struct_events[0].events[0].args,
        vec![
            Type::Slice(std::sync::Arc::new(Type::Int)),
            Type::Optional(std::sync::Arc::new(Type::Int))
        ]
    );
    assert_eq!(
        binary::decode(&binary::encode(&module).unwrap()).unwrap(),
        module
    );
}

#[test]
fn generic_struct_event_templates_are_not_runtime_descriptors() {
    let module =
        compile("struct Container[T] {\n\tT value;\n\tevent Changed(T value);\n}\nfn Main() {}\n")
            .unwrap();
    assert!(module.execution.struct_events.is_empty());
    assert!(
        compile("struct Container[T] {\n\tevent Changed(Missing value);\n}\nfn Main() {}\n")
            .is_err()
    );
}

#[test]
fn generic_struct_event_type_mismatches_and_constraints_are_rejected() {
    let prefix = "struct Container[T] {\n\tevent Changed(T value);\n}\n";
    for body in [
        "\tContainer[int] item;\n\temit item.Changed(\"wrong\");\n",
        "\tContainer[int] item;\n\tonevent item.Changed(string value) {}\n",
        "\tContainer[int, string] item;\n",
    ] {
        assert!(compile(&format!("{prefix}fn Main() {{\n{body}}}\n")).is_err());
    }
    assert!(compile("struct Container[T numeric] {\n\tevent Changed(T value);\n}\nfn Main() {\n\tContainer[string] item;\n}\n").is_err());
    assert!(compile("struct Container[T] {\n\tevent Changed(T value);\n}\nfn Container[U]::Send(self, U value) {\n\temit self.Changed(value);\n}\nfn Main() {}\n").is_err());
}

const GENERIC_EVENT_PROVIDER: &str = r#"export struct Container[T] {
	T value;
	event Hidden(T value);
	export event Changed(T value);
}
export fn Container[T]::Set(self, T value) {
	self.value = value;
	emit self.Hidden(value);
	emit self.Changed(value);
}
export specialize Container[int];
export specialize Container[string];
"#;

#[test]
fn public_generic_struct_events_roundtrip_and_dispatch_across_modules() {
    let libs = cross_module_library(GENERIC_EVENT_PROVIDER);
    let provider = binary::decode(&libs[0].1).unwrap();
    assert_eq!(provider.execution.struct_events.len(), 2);
    assert_eq!(provider.function_exports.len(), 2);
    for group in &provider.execution.struct_events {
        let spec = group.specialization.as_ref().unwrap();
        assert_eq!(group.events[0].args, spec.args);
        assert_eq!(group.events[1].args, spec.args);
        assert!(!group.events[0].exported);
    }
    let source = r#"@use connection "demo/connection"
state int seen = 0;
state int values = 0;
fn Main() {
	connection::Container[int] a;
	connection::Container[int] b;
	connection::Container[string] c;
	onevent a.Changed(int value) {
		seen = seen * 10 + value;
	}
	onevent b.Changed(int value) {
		seen = seen * 10 + value;
	}
	onevent c.Changed(string value) {
		if value == "ok" {
			seen = seen * 10 + 3;
		}
	}
	a.Set(4);
	b.Set(2);
	c.Set("ok");
	emit a.Changed(1);
	values = a.value * 10 + b.value;
}
export fn Read() int {
	return seen;
}
export fn Values() int {
	return values;
}
"#;
    let module = cross_module_app(source, &libs).unwrap();
    assert_eq!(module.execution.struct_events.len(), 2);
    for group in &module.execution.struct_events {
        assert_eq!(group.events.len(), 1);
        assert_eq!(group.events[0].name, "Changed");
        assert!(group.events[0].exported);
    }
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(vm.invoke("Values", &[]).unwrap(), Some(Value::Int(42)));
    for _ in 0..4 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(4231)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn public_generic_events_require_available_concrete_contracts_and_public_names() {
    let libs = cross_module_library(GENERIC_EVENT_PROVIDER);
    for body in [
        "\tconnection::Container[int] a;\n\temit a.Hidden(1);\n",
        "\tconnection::Container[int] a;\n\tonevent a.Hidden(int value) {}\n",
        "\tconnection::Container[int] a;\n\temit a.Changed(\"wrong\");\n",
        "\tconnection::Container[string] a;\n\tonevent a.Changed(int value) {}\n",
        "\tconnection::Container[bool] a;\n\temit a.Changed(true);\n",
        "\tconnection::Container[bool] a;\n\ta.Set(true);\n",
    ] {
        let source = format!("@use connection \"demo/connection\"\nfn Main() {{\n{body}}}\n");
        assert!(
            cross_module_app(&source, &libs).is_err(),
            "accepted {source}"
        );
    }
}

#[test]
fn public_generic_event_contracts_reject_forged_provenance_and_signatures() {
    let libs = cross_module_library(GENERIC_EVENT_PROVIDER);
    let source = "@use connection \"demo/connection\"\nfn Main() {}\n";
    let module = cross_module_app(source, &libs).unwrap();
    let mut forged = module.clone();
    forged.execution.struct_events[0]
        .specialization
        .as_mut()
        .unwrap()
        .args = vec![Type::Bool];
    assert!(verifier::verify(&forged).is_err());
    let mut forged = module.clone();
    forged.execution.struct_events[0].events[0].exported = false;
    assert!(verifier::verify(&forged).is_err());
    let mut forged = module.clone();
    forged.execution.struct_events[0].specialization = None;
    assert!(Program::link(&binary::encode(&forged).unwrap(), &libs).is_err());
    let mut forged = module.clone();
    forged.execution.struct_events[0].events[0].name = "Hidden".into();
    assert!(Program::link(&binary::encode(&forged).unwrap(), &libs).is_err());
    let mut forged = module;
    forged.execution.struct_events[0].events[0].args[0] = Type::Bool;
    assert!(Program::link(&binary::encode(&forged).unwrap(), &libs).is_err());
}

#[test]
fn public_generic_event_templates_without_specializations_have_no_runtime_descriptor() {
    let libs = cross_module_library(
        "export struct Container[T] {\n\tT value;\n\texport event Changed(T value);\n}\n",
    );
    let provider = binary::decode(&libs[0].1).unwrap();
    assert_eq!(provider.type_exports.len(), 1);
    assert!(provider.execution.struct_events.is_empty());
    let source = "@use connection \"demo/connection\"\nfn Main() {\n\tconnection::Container[int] a;\n\temit a.Changed(42);\n}\n";
    assert!(cross_module_app(source, &libs).is_err());
}

#[test]
fn public_generic_event_specializations_preserve_constraints() {
    let source = "export struct Container[T numeric] {\n\tT value;\n\texport event Changed(T value);\n}\nexport specialize Container[string];\n";
    assert!(compiler::compile_named_for_language(
        &[source],
        true,
        Some("demo/containers"),
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus
    )
    .is_err());
}

#[test]
fn nested_field_events_keep_independent_identity_across_field_updates() {
    let mut vm = instance_vm(
        r#"state int seen = 0;
struct Connection {
	int value;
	event Changed(int value);
}
struct Pair {
	Connection left;
	Connection right;
}
struct Server {
	Pair pair;
	int port;
}
fn Main() {
	Server server;
	onevent server.pair.left.Changed(int value) {
		seen = seen * 10 + value;
	}
	onevent server.pair.right.Changed(int value) {
		seen = seen * 10 + value;
	}
	server.port = 80;
	server.pair.left.value = 2;
	emit server.pair.left.Changed(server.pair.left.value);
	emit server.pair.right.Changed(3);
	Server copy = server;
	emit copy.pair.left.Changed(9);
	server.pair.left = copy.pair.left;
	emit server.pair.left.Changed(9);
	emit server.pair.right.Changed(4);
	server.pair = copy.pair;
	emit server.pair.right.Changed(9);
	onevent server.pair.left.Changed(int value) {
		seen = seen * 10 + value;
	}
	server = copy;
	emit server.pair.left.Changed(9);
}
export fn Read() int {
	return seen;
}
"#,
    );
    vm.invoke("Main", &[]).unwrap();
    for _ in 0..3 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(234)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn nested_event_methods_write_back_and_keep_sibling_updates() {
    let mut vm = instance_vm(
        r#"state int seen = 0;
state int values = 0;
struct Connection {
	int value;
	event Changed(int value);
}
fn Connection::Notify(self, int value) int {
	self.value = value;
	emit self.Changed(value);
	return value;
}
struct Server {
	Connection left;
	Connection right;
}
fn Main() {
	Server server;
	onevent server.left.Changed(int value) {
		seen = seen * 10 + value;
	}
	onevent server.right.Changed(int value) {
		seen = seen * 10 + value;
	}
	int result = server.left.Notify(server.right.Notify(4) + 1);
	values = result * 100 + server.left.value * 10 + server.right.value;
	Server other;
	other.left.Notify(9);
	values = values + other.left.value;
}
export fn Read() int {
	return seen;
}
export fn Values() int {
	return values;
}
"#,
    );
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(vm.invoke("Values", &[]).unwrap(), Some(Value::Int(563)));
    for _ in 0..2 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(45)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn nested_event_paths_are_checked_and_unsupported_aliases_fail_closed() {
    let prefix = "struct Connection {\n\tint value;\n\tevent Changed(int value);\n}\nfn Connection::Notify(self, int value) int {\n\tself.value = value;\n\temit self.Changed(value);\n\treturn value;\n}\nstruct Server {\n\tConnection connection;\n\tint port;\n}\n";
    for body in [
        "\tServer server;\n\temit server.missing.Changed(1);\n",
        "\tServer server;\n\temit server.port.Changed(1);\n",
        "\tServer server;\n\temit server.connection.Changed(true);\n",
        "\tServer server;\n\tonevent server.connection.Changed(string value) {}\n",
        "\tServer server;\n\tserver.port = server.connection.Notify(1);\n",
        "\tServer server;\n\tdefer server.connection.Notify(1);\n",
    ] {
        let source = format!("{prefix}fn Main() {{\n{body}}}\n");
        assert!(
            compile(&source).is_err(),
            "accepted invalid nested event source: {source}"
        );
    }
}

#[test]
fn nested_imported_instance_uses_public_contract_and_method_identity() {
    let libs = cross_module_library(CROSS_MODULE_PROVIDER);
    let source = r#"@use connection "demo/connection"
state int seen = 0;
state int value = 0;
struct Server {
	connection::Connection connection;
}
fn Main() {
	Server server;
	onevent server.connection.Changed(int next) {
		seen = next;
	}
	server.connection.Notify(42);
	value = server.connection.value;
}
export fn Read() int {
	return seen;
}
export fn Value() int {
	return value;
}
"#;
    let app = cross_module_app(source, &libs).unwrap();
    let bytes = binary::encode(&app).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), app);
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(vm.invoke("Value", &[]).unwrap(), Some(Value::Int(42)));
    assert_eq!(
        vm.poll().unwrap(),
        Some(nexa::vm::Execution::Completed(None))
    );
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
    assert!(vm.poll().unwrap().is_none());
    assert!(cross_module_app(
        &source.replace(
            "connection.Changed(int next)",
            "connection.Hidden(int next)"
        ),
        &libs
    )
    .is_err());
}

#[test]
fn ordinary_nested_methods_do_not_allocate_event_identities() {
    let source = r#"struct Connection {
	int value;
	event Changed(int value);
}
fn Connection::Get(self) int {
	return self.value;
}
struct Server {
	Connection connection;
}
fn Main() {
	Server server;
	server.connection.value = 42;
	int value = server.connection.Get();
}
"#;
    let with_events = compile(source).unwrap();
    let without_events = compile(&source.replace("\tevent Changed(int value);\n", "")).unwrap();
    assert_eq!(with_events.functions, without_events.functions);
}

#[test]
fn value_parameters_own_independent_direct_and_nested_event_instances() {
    let mut vm = instance_vm(
        r#"state int seen = 0;
state int result = 0;
struct Connection {
	int value;
	event Changed(int value);
}
struct Server {
	Connection connection;
}
fn Connection::Notify(self, int value) {
	self.value = value;
	emit self.Changed(value);
}
fn Direct(Connection copy) int {
	onevent copy.Changed(int value) {
		seen = seen * 10 + value;
	}
	copy.Notify(2);
	return copy.value;
}
fn Nested(Server copy) int {
	onevent copy.connection.Changed(int value) {
		seen = seen * 10 + value;
	}
	copy.connection.Notify(3);
	return copy.connection.value;
}
fn MethodOnly(Connection copy) int {
	copy.Notify(9);
	return copy.value;
}
fn Main() {
	Connection first = Connection(1);
	Server server;
	onevent first.Changed(int value) {
		seen = seen * 10 + value;
	}
	onevent server.connection.Changed(int value) {
		seen = seen * 10 + value;
	}
	result = Direct(first) * 1000 + Nested(server) * 100 + MethodOnly(first) * 10 + first.value + server.connection.value;
	emit first.Changed(4);
	emit server.connection.Changed(5);
}
export fn Read() int {
	return seen;
}
export fn Result() int {
	return result;
}
"#,
    );
    vm.invoke("Main", &[]).unwrap();
    assert_eq!(vm.invoke("Result", &[]).unwrap(), Some(Value::Int(2391)));
    for _ in 0..4 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(2345)));
    assert!(vm.poll().unwrap().is_none());
}

const SCOPED_INSTANCES: &str = r#"state int seen = 0;
struct Connection {
	int value;
	event Changed(int value);
}
struct Server {
	Connection connection;
}
fn Main() {
	Connection outer;
	onevent outer.Changed(int value) {
		seen = seen * 10 + value;
	}
	if true {
		Server server;
		onevent server.connection.Changed(int value) {
			seen = seen * 10 + value;
		}
		emit server.connection.Changed(1);
	}
	for int i = 0; i < 3; i++ {
		Connection local;
		onevent local.Changed(int value) {
			seen = seen * 10 + value;
		}
		emit local.Changed(i + 2);
		if i == 0 {
			continue;
		}
		break;
	}
	for int i, Connection item = range Connection[]{Connection(4), Connection(5)} {
		onevent item.Changed(int value) {
			seen = seen * 10 + value;
		}
		emit item.Changed(item.value);
		if i == 0 {
			continue;
		}
	}
	switch 1 {
		case 1:
		Connection temporary;
		onevent temporary.Changed(int value) {
			seen = seen * 10 + value;
		}
		emit temporary.Changed(6);
		break;
		default:
		emit outer.Changed(9);
	}
	emit outer.Changed(7);
}
export fn Read() int {
	return seen;
}
"#;

#[test]
fn scoped_identity_roots_are_cleared_on_fallthrough_break_and_continue() {
    use nexa::{Op, ReferenceType};
    let module = compile(SCOPED_INSTANCES).unwrap();
    let main = module.functions.iter().find(|f| f.name == "Main").unwrap();
    let clears: Vec<_> = main.code.windows(2).filter_map(|pair| match pair {
        [Op::Const(Value::NullReference(ReferenceType::StructInstance(_))), Op::StoreLocal(slot)] => Some(*slot),
        _ => None,
    }).collect();
    // The first local is the outer instance; none of its nested scopes own it.
    assert!(!clears.contains(&0));
    assert_eq!(
        clears
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
    assert!(clears.len() >= 6);
    let mut vm = instance_vm(SCOPED_INSTANCES);
    vm.invoke("Main", &[]).unwrap();
    // Already-staged deliveries survive release of their originating instances.
    for _ in 0..7 {
        assert_eq!(
            vm.poll().unwrap(),
            Some(nexa::vm::Execution::Completed(None))
        );
    }
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(1234567)));
    assert!(vm.poll().unwrap().is_none());
}

#[test]
fn verifier_rejects_instance_null_as_an_arbitrary_operand() {
    use nexa::{Op, ReferenceType};
    let mut module = compile(SCOPED_INSTANCES).unwrap();
    let main = module
        .functions
        .iter_mut()
        .find(|f| f.name == "Main")
        .unwrap();
    let clear = main
        .code
        .iter()
        .position(|op| {
            matches!(
                op,
                Op::Const(Value::NullReference(ReferenceType::StructInstance(_)))
            )
        })
        .unwrap();
    main.code[clear + 1] = Op::Pop;
    assert!(verifier::verify(&module)
        .unwrap_err()
        .contains("struct instance null must clear a local"));
}
