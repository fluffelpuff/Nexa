//! Headless NX# components use the existing lifecycle, scopes and scheduler.
use nexa::{
    linker::Program,
    ui::Patch,
    vm::{Execution, HostCapabilities, Limits, Vm},
    *,
};
use nexa_compiler::compiler;

fn registry() -> contracts::Registry {
    contracts::parse(include_str!("fixtures/ui.rows")).unwrap()
}
fn compile(source: &str) -> Result<Module> {
    compiler::compile_with_registry(&[source], false, &[], &registry())
}
fn machine(source: &str, ui_enabled: bool) -> Vm {
    let module = compile(source).unwrap();
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    Vm::new_with_capabilities(
        Program::link_with_registry(&bytes, &[], &registry()).unwrap(),
        Limits::default(),
        HostCapabilities {
            ui_enabled,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn only_explicit_virtual_components_may_omit_the_view() {
    assert_eq!(
        compile("component Main() {\n}\n").unwrap_err(),
        "line 2: component requires view"
    );
    assert!(compile("virtual component Main() {\n\tviewnml {\n\t\t<column/>\n\t}\n}\n").is_err());
    assert!(
        compile("virtual component Main() {\n\tviewnxdart {\n\t\tColumn();\n\t}\n}\n").is_err()
    );
    assert!(compile(
        "virtual component V() {\n\tslot content;\n}\nvirtual component Main() {\n}\n"
    )
    .is_err());
    let mut module = compile("virtual component Main() {\n}\n").unwrap();
    assert!(module.ui.as_ref().unwrap().virtual_root);
    module.ui.as_mut().unwrap().virtual_root = false;
    assert!(verifier::verify(&module).is_err());
}

#[test]
fn virtual_root_mounts_without_renderer_and_runs_existing_timers() {
    let mut vm = machine(
        r#"@use text
state int count = 0;
export fn Count() int {
	return count;
}
virtual component Main() {
	on mount {
		count++;
	}
	timer after 1 {
		count++;
		await text::PrintLine("virtual");
	}
	on unmount {
		count++;
	}
}
"#,
        false,
    );
    vm.mount().unwrap();
    assert!(vm.mounted());
    assert!(vm.view_roots().is_empty());
    let initial = vm.take_patches();
    assert_eq!(initial.generation, 0);
    assert!(initial.patches.is_empty());
    assert_eq!(vm.invoke("Count", &[]).unwrap(), Some(Value::Int(1)));
    assert!(vm.has_pending_timers());
    vm.advance_time(1).unwrap();
    let Some(Execution::AwaitingHost(request)) = vm.poll().unwrap() else {
        panic!("expected text output")
    };
    assert_eq!(request.function.get(), text_host::PRINT_LINE);
    assert_eq!(request.args, vec![Value::text("virtual").unwrap()]);
    assert_eq!(
        vm.resume(request.sequence, None).unwrap(),
        Execution::Completed(None)
    );
    assert_eq!(vm.invoke("Count", &[]).unwrap(), Some(Value::Int(2)));
    assert!(!vm.has_pending_timers());
    assert!(vm.take_patches().patches.is_empty());
    vm.unmount().unwrap();
    assert!(vm.take_patches().patches.is_empty());
    assert_eq!(vm.invoke("Count", &[]).unwrap(), Some(Value::Int(3)));
}

#[test]
fn virtual_child_is_initialized_at_mount_and_emits_no_render_nodes() {
    let mut vm = machine(
        r#"virtual component Counter(int initial) {
	state int count = initial;
	event Changed(int value);
	on mount {
		count++;
	}
	timer after 1 {
		emit Changed(count);
	}
}
component Main() {
	state int result = 0;
	fn Changed(int value) {
		result = value;
	}
	viewnml {
		<column><Counter initial={41} on:Changed={Changed}/><text>{result}</text></column>
	}
}
"#,
        true,
    );
    vm.mount().unwrap();
    let batch = vm.take_patches();
    assert_eq!(
        batch
            .patches
            .iter()
            .filter(|p| matches!(p, Patch::Create { .. }))
            .count(),
        2
    );
    vm.advance_time(1).unwrap();
    assert!(vm.poll().unwrap().is_some());
    assert!(vm.take_patches().patches.is_empty());
    assert!(vm.poll().unwrap().is_some());
    assert!(vm.take_patches().patches.contains(&Patch::Set {
        node: 1,
        property: nexa::contracts::property_id("text", "text"),
        value: Value::text("42").unwrap(),
    }));
}

#[test]
fn virtual_component_cannot_be_created_after_first_view() {
    let mut vm = machine(
        r#"virtual component Hidden() {
}
component Main() {
	state bool visible = false;
	fn Show() {
		visible = true;
	}
	viewnml {
		<column><button on:click={Show}/><if when={visible}><Hidden/></if></column>
	}
}
"#,
        true,
    );
    vm.mount().unwrap();
    let batch = vm.take_patches();
    let error = vm
        .dispatch(
            batch.generation,
            1,
            nexa::contracts::component_event_id("button", "click"),
            &[],
        )
        .unwrap_err();
    assert!(error.contains("virtual component must be created before the first view"));
    assert!(vm.take_patches().patches.is_empty());
}
