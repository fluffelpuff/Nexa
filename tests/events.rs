//! Component event delivery, argument evaluation, cancellation and conditional listener routing.

use nexa::{
    linker::Program,
    ui::Patch,
    vm::{Execution, Limits, Vm},
    *,
};
use nexa_compiler::compiler;

/// Parses the UI fixture into a `contracts::Registry`; panics on fixture errors.
fn registry() -> contracts::Registry {
    contracts::parse(include_str!("fixtures/ui.rows")).unwrap()
}

/// Compiles application `src` (`&str`) with named binary `libs` (`&[(String, Vec<u8>)]`) and
/// registry `r` (`&contracts::Registry`). Returns an unmounted `Vm` using default limits; panics if
/// setup or the binary round-trip assertion fails.
fn make(src: &str, libs: &[(String, Vec<u8>)], r: &contracts::Registry) -> Vm {
    let m = compiler::compile_with_registry(&[src], false, libs, r).unwrap();
    let b = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&b).unwrap(), m);
    Vm::new_with_capabilities(
        Program::link_with_registry(&b, libs, r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap()
}

/// Collects click-listener node handles from patch batch `b` (`&ui::Batch`). Returns `Vec<u16>` in
/// patch order; does not mutate the batch.
fn buttons(b: &ui::Batch) -> Vec<u16> {
    b.patches
        .iter()
        .filter_map(|p| match p {
            Patch::Listen { node, event }
                if *event == nexa::contracts::component_event_id("button", "click") =>
            {
                Some(*node)
            }
            _ => None,
        })
        .collect()
}

/// Dispatches an empty-argument click to mutable VM `v` (`&mut Vm`) for generation `g` (`u64`) and
/// `node` (`u16`). Returns `Result<Execution>`; forwards dispatch errors and may update VM state or
/// suspend execution.
fn click(v: &mut Vm, g: u64, node: u16) -> Result<Execution> {
    v.dispatch(
        g,
        node,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
}

/// Checks whether batch `b` (`&ui::Batch`) contains a string-valued Set patch equal to `s`
/// (`&str`). Returns `bool` without altering the batch.
fn shown(b: &ui::Batch, s: &str) -> bool {
    b.patches.iter().any(|p| {
        matches!(p, Patch::Set {
        value: Value::String(v),
        ..
    }
    if v.as_ref() == s)
    })
}

/// Checks library event delivery through polling and that an emission without a registered listener
/// schedules no callback.
#[test]
fn library_events_and_optional_listeners() {
    let r = registry();
    let lib = compiler::compile_named(
        &[include_str!("fixtures/events-lib.nxsh")],
        true,
        Some("demo/events"),
        &[],
        &r,
    )
    .unwrap();
    let libs = vec![("demo/events".into(), binary::encode(&lib).unwrap())];
    let mut vm = make(include_str!("fixtures/events.nxsh"), &libs, &r);
    vm.mount().unwrap();
    let b = vm.take_patches();
    let nodes = buttons(&b);
    assert_eq!(nodes.len(), 2);
    click(&mut vm, b.generation, nodes[0]).unwrap();
    assert!(vm.take_patches().patches.is_empty());
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert!(shown(&vm.take_patches(), "Last: 42"));
    click(&mut vm, b.generation, nodes[1]).unwrap();
    vm.take_patches();
    assert_eq!(vm.poll().unwrap(), None);
}

/// Emits an event before a deliberate fault and requires rollback to suppress both UI patches and
/// queued delivery.
#[test]
fn failed_turn_does_not_deliver_an_event() {
    let mut vm = make(
        r#"component Child() {
	event changed(int arg0);
	fn fail() {
		emit changed(42);
		int zero = 0;
		int unused = 1 / zero;
	}
	viewnml {
		<button on:click={fail}>Fail</button>
	}
}
component Main() {
	state int n = 0;
	fn change(int value) {
		n = value;
	}
	viewnml {
		<column><text>{n}</text><Child on:changed={change}/></column>
	}
}
"#,
        &[],
        &registry(),
    );
    vm.mount().unwrap();
    let b = vm.take_patches();
    assert!(click(&mut vm, b.generation, buttons(&b)[0]).is_err());
    assert!(vm.take_patches().patches.is_empty());
    assert_eq!(vm.poll().unwrap(), None);
}

/// Rejects unknown emitted events and mismatched emission or listener argument types.
#[test]
fn wrong_signature_and_event_without_owner_rejected() {
    let r = registry();
    for source in [
    "component Main() {\n\tfn f() {\n\t\temit unknown();\n\t}\n\tviewnml {\n\t\t<text/>\n\t}\n}\n",
    "component Child() {\n\tevent changed(int arg0);\n\tfn f() {\n\t\temit changed(true);\n\t}\n\tviewnml {\n\t\t<button on:click={f}/>\n\t}\n}\ncomponent Main() {\n\tviewnml {\n\t\t<Child/>\n\t}\n}\n",
    "component Child() {\n\tevent changed(int arg0);\n\tviewnml {\n\t\t<text/>\n\t}\n}\ncomponent Main() {\n\tfn f(bool n) {}\n\tviewnml {\n\t\t<Child on:changed={f}/>\n\t}\n}\n",
    ] {
        assert!(compiler::compile_with_registry(&[source], false, &[], &r).is_err(), "accepted {source}");
    }
}

/// Checks that a child event updates the state of its own parent instance, not a sibling parent.
#[test]
fn nested_listener_uses_owning_instance_scope() {
    let mut vm = make(
        r#"component Child() {
	event changed(int arg0);
	fn choose() {
		emit changed(42);
	}
	viewnml {
		<button on:click={choose}>Choose</button>
	}
}
component Parent(string label) {
	state int n = 0;
	fn change(int value) {
		n = value;
	}
	viewnml {
		<column><text>{label}: {n}</text><Child on:changed={change}/></column>
	}
}
component Main() {
	viewnml {
		<column><Parent label="First"/><Parent label="Second"/></column>
	}
}
"#,
        &[],
        &registry(),
    );
    vm.mount().unwrap();
    let b = vm.take_patches();
    click(&mut vm, b.generation, buttons(&b)[1]).unwrap();
    vm.take_patches();
    vm.poll().unwrap();
    let b = vm.take_patches();
    assert!(shown(&b, "Second: 42"));
    assert!(!shown(&b, "First: 42"));
}

/// Checks current state and keyed row arguments are evaluated at dispatch time, including after
/// reordering and rejecting stale generations.
#[test]
fn explicit_event_arguments_are_lazy_and_follow_keyed_context() {
    let mut vm = make(
        include_str!("../examples/event-arguments/Main.nxsh"),
        &[],
        &registry(),
    );
    vm.mount().unwrap();
    let b = vm.take_patches();
    assert!(shown(&b, "Count: 0"));
    let ids = buttons(&b);
    assert_eq!(ids.len(), 7);
    click(&mut vm, b.generation, ids[0]).unwrap();
    assert!(shown(&vm.take_patches(), "Count: 1"));
    click(&mut vm, b.generation, ids[1]).unwrap();
    assert!(shown(&vm.take_patches(), "Count: 6"));
    click(&mut vm, b.generation, ids[3]).unwrap();
    assert!(shown(&vm.take_patches(), "Step: 3"));
    click(&mut vm, b.generation, ids[2]).unwrap();
    assert!(shown(&vm.take_patches(), "Count: 9"));
    click(&mut vm, b.generation, ids[4]).unwrap();
    let moved = vm.take_patches();
    assert!(moved
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Move { .. })));
    assert!(click(&mut vm, b.generation, ids[6]).is_err());
    click(&mut vm, moved.generation, ids[6]).unwrap();
    assert!(shown(&vm.take_patches(), "Count: 29"));
    click(&mut vm, moved.generation, ids[5]).unwrap();
    assert!(shown(&vm.take_patches(), "Count: 39"));
}

/// Checks custom-event argument expressions read the receiving parent's state rather than
/// implicitly forwarding the emitted value.
#[test]
fn explicit_arguments_use_parent_scope_for_custom_events() {
    let mut vm = make(
        r#"component Child() {
	event chosen(int arg0);
	fn send() {
		emit chosen(99);
	}
	viewnml {
		<button on:click={send()}>Send</button>
	}
}
component Parent(string label) {
	state int n = 0;
	fn assign(int value) {
		n = value;
	}
	viewnml {
		<column><text>{label}: {n}</text><Child on:chosen={assign(n+2)}/></column>
	}
}
component Main() {
	viewnml {
		<column><Parent label="First"/><Parent label="Second"/></column>
	}
}
"#,
        &[],
        &registry(),
    );
    vm.mount().unwrap();
    let b = vm.take_patches();
    let ids = buttons(&b);
    click(&mut vm, b.generation, ids[1]).unwrap();
    vm.take_patches();
    vm.poll().unwrap();
    let result = vm.take_patches();
    assert!(shown(&result, "Second: 2"));
    assert!(!shown(&result, "First: 2"));
}

/// Round-trips and delivers component event payloads above the former eight-argument cap.
#[test]
fn component_event_arguments_use_existing_budgets() {
    let mut vm = make(
        r#"component Child() {
	event chosen(int arg0, int arg1, int arg2, int arg3, int arg4, int arg5, int arg6, int arg7, int arg8);
	fn send() {
		emit chosen(1, 2, 3, 4, 5, 6, 7, 8, 9);
	}
	viewnml {
		<button on:click={send}/>
	}
}
component Main() {
	state int n = 0;
	fn receive(int a, int b, int c, int d, int e, int f, int g, int h, int i) {
		n = a + i;
	}
	viewnml {
		<column><Child on:chosen={receive}/><text>{n}</text></column>
	}
}
"#,
        &[],
        &registry(),
    );
    vm.mount().unwrap();
    let batch = vm.take_patches();
    click(&mut vm, batch.generation, buttons(&batch)[0]).unwrap();
    vm.take_patches();
    assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
    assert!(shown(&vm.take_patches(), "10"));
}

/// Round-trips explicit listener arguments above the former eight-argument cap.
#[test]
fn explicit_event_arguments_use_existing_budgets() {
    let mut vm = make(
        r#"component Main() {
	state int n = 0;
	fn receive(int a, int b, int c, int d, int e, int f, int g, int h, int i) {
		n = a + i;
	}
	viewnml {
		<column><button on:click={receive(1,2,3,4,5,6,7,8,9)}/><text>{n}</text></column>
	}
}
"#,
        &[],
        &registry(),
    );
    vm.mount().unwrap();
    let batch = vm.take_patches();
    click(&mut vm, batch.generation, buttons(&batch)[0]).unwrap();
    assert!(shown(&vm.take_patches(), "10"));
}

/// Rejects wrong arity, argument and handler types, side-effectful expressions and forged listener
/// argument metadata.
#[test]
fn explicit_event_arguments_reject_wrong_types_side_effects_and_forged_ids() {
    let r = registry();
    for source in [
    "component Main() {\n\tfn f(int n) {}\n\tviewnml {\n\t\t<button on:click={f(true)}/>\n\t}\n}\n",
    "component Main() {\n\tfn f(int n) {}\n\tviewnml {\n\t\t<button on:click={f()}/>\n\t}\n}\n",
    "component Main() {\n\tfn f(int n) {}\n\tfn g() int {\n\t\treturn 1;\n\t}\n\tviewnml {\n\t\t<button on:click={f(g())}/>\n\t}\n}\n",
    "component Main() {\n\tfn f(int n) int {\n\t\treturn n;\n\t}\n\tviewnml {\n\t\t<button on:click={f(1)}/>\n\t}\n}\n",
    ] {
        assert!(compiler::compile_with_registry(&[source], false, &[], &r).is_err(), "accepted {source}");
    }
    let mut m = compiler::compile_with_registry(&["component Main() {\n\tfn f(int n) {}\n\tviewnml {\n\t\t<button on:click={f(1)}/>\n\t}\n}\n"], false, &[], &r).unwrap();
    let l = &mut m.ui.as_mut().unwrap().nodes[0].listeners[0];
    l.arguments = Some(vec![l.handler]);
    assert!(verifier::verify(&m).is_err());
    let l = &mut m.ui.as_mut().unwrap().nodes[0].listeners[0];
    l.arguments = Some(vec![]);
    assert!(verifier::verify(&m).is_err());
}

/// Checks an explicit-argument asynchronous handler submits the expected host argument and can be
/// cancelled by its original function identity.
#[test]
fn explicit_async_handler_preserves_cancellation_identity() {
    let r = contracts::parse(include_str!("fixtures/task-cancel.rows")).unwrap();
    let mut vm = make(
        r#"@use demo "demo"
component Main() {
	state int n = 0;
	async fn load(int amount) {
		n = await demo::Double(amount);
	}
	fn cancel() {
		cancelTask(load);
	}
	viewnml {
		<column><button on:click={load(21)}>Load</button><button on:click={cancel}>Cancel</button><text>{n}</text></column>
	}
}
"#,
        &[],
        &r,
    );
    vm.mount().unwrap();
    let b = vm.take_patches();
    let ids = buttons(&b);
    let Execution::AwaitingHost(request) = click(&mut vm, b.generation, ids[0]).unwrap() else {
        panic!("expected host request")
    };
    assert_eq!(request.args, vec![Value::Int(21)]);
    vm.take_patches();
    click(&mut vm, b.generation, ids[1]).unwrap();
    vm.take_patches();
    assert!(vm.pending_requests().is_empty());
    assert!(vm.resume(request.sequence, Some(Value::Int(42))).is_err());
}

/// Checks listener replacement and removal update the generation without recreating nodes,
/// rejecting stale and disabled routes.
#[test]
fn conditional_events_switch_without_recreating_nodes_and_reject_stale_events() {
    let mut vm = make(
        include_str!("../examples/conditional-events/Main.nxsh"),
        &[],
        &registry(),
    );
    vm.mount().unwrap();
    let b = vm.take_patches();
    let g = b.generation;
    let ids = buttons(&b);
    assert_eq!(ids.len(), 2);
    let login = ids[0];
    let toggle = ids[1];
    let add = b
        .patches
        .iter()
        .find_map(|p| match p {
            Patch::Set {
                node,
                value: Value::String(s),
                ..
            } if s.as_ref() == "+5" => Some(*node),
            _ => None,
        })
        .unwrap();
    let event = nexa::contracts::component_event_id("button", "click");
    assert!(shown(&b, "Log in"));
    assert!(click(&mut vm, g, add).is_err());
    // Queue an event under the old route so the test can detect stale delivery after switching.
    vm.enqueue_event(g, login, event, &[]).unwrap();
    click(&mut vm, g, login).unwrap();
    let next = vm.take_patches();
    assert!(shown(&next, "Log out"));
    assert_eq!(next.generation, g + 1);
    assert!(next
        .patches
        .contains(&Patch::Unlisten { node: login, event }));
    assert!(next.patches.contains(&Patch::Listen { node: login, event }));
    assert!(!next.patches.iter().any(|p| matches!(
        p,
        Patch::Create { .. } | Patch::Remove { .. } | Patch::Move { .. }
    )));
    assert!(click(&mut vm, g, login).is_err());
    assert_eq!(vm.poll().unwrap(), None);
    click(&mut vm, next.generation, login).unwrap();
    let next = vm.take_patches();
    assert!(shown(&next, "Log in"));
    click(&mut vm, next.generation, toggle).unwrap();
    let next = vm.take_patches();
    assert!(next.patches.contains(&Patch::Listen { node: add, event }));
    click(&mut vm, next.generation, add).unwrap();
    let next = vm.take_patches();
    assert!(shown(&next, "Count: 5"));
    click(&mut vm, next.generation, toggle).unwrap();
    let next = vm.take_patches();
    assert!(next.patches.contains(&Patch::Unlisten { node: add, event }));
    assert!(click(&mut vm, next.generation, add).is_err());
}

/// Rejects conflicting listener declarations, non-Boolean guards, invalid inactive branches and
/// forged duplicate guard routes.
#[test]
fn conditional_events_validate_every_branch_and_reject_ambiguous_routes() {
    let r = registry();
    for source in [
    "component Main() {\n\tfn f() {}\n\tviewnml {\n\t\t<button on:click={f}><on:click={f}/></button>\n\t}\n}\n",
    "component Main() {\n\tfn f() {}\n\tviewnml {\n\t\t<button><if when={true}><on:click={f}/></if><if when={false}><on:click={f}/></if></button>\n\t}\n}\n",
    "component Main() {\n\tfn f() {}\n\tviewnml {\n\t\t<button><if when={1}><on:click={f}/></if></button>\n\t}\n}\n",
    "component Main() {\n\tfn f(int n) {}\n\tviewnml {\n\t\t<button><if when={false}><on:click={f(true)}/></if></button>\n\t}\n}\n",
    "component Main() {\n\tfn f() {}\n\tviewnml {\n\t\t<on:click={f}/>\n\t}\n}\n",
    "component Main() {\n\tfn f() {}\n\tviewnml {\n\t\t<button><on:click={f}></on:click></button>\n\t}\n}\n",
    ] {
        assert!(compiler::compile_with_registry(&[source], false, &[], &r).is_err(), "accepted {source}");
    }
    let mut m = compiler::compile_with_registry(&["component Main() {\n\tfn f() {}\n\tfn g() {}\n\tviewnml {\n\t\t<button><if when={true}><on:click={f}/><else><on:click={g}/></else></if></button>\n\t}\n}\n"], false, &[], &r).unwrap();
    let listeners = &mut m.ui.as_mut().unwrap().nodes[0].listeners;
    let guards = listeners[0].guards.clone();
    listeners[1].guards = guards;
    assert!(verifier::verify(&m).is_err());
}

/// Checks a queued custom event is discarded when its route changes before delivery and subsequent
/// events reach the new listener.
#[test]
fn conditional_custom_listener_drops_queued_event_after_route_change() {
    let mut vm = make(
        r#"component Child() {
	event chosen(int arg0);
	fn send() {
		emit chosen(1);
	}
	viewnml {
		<button><on:click={send}/>Send</button>
	}
}
component Main() {
	state bool first = true;
	state int count = 0;
	fn toggle() {
		first = !first;
	}
	fn a(int n) {
		count = n;
	}
	fn b(int n) {
		count = n + 10;
	}
	viewnml {
		<column><Child><if when={first}><on:chosen={a}/><else><on:chosen={b}/></else></if></Child><button on:click={toggle}>Toggle</button><text>{count}</text></column>
	}
}
"#,
        &[],
        &registry(),
    );
    vm.mount().unwrap();
    let initial = vm.take_patches();
    let ids = buttons(&initial);
    click(&mut vm, initial.generation, ids[0]).unwrap();
    let batch = vm.take_patches();
    click(&mut vm, batch.generation, ids[1]).unwrap();
    let batch = vm.take_patches();
    assert_eq!(vm.poll().unwrap(), None);
    click(&mut vm, batch.generation, ids[0]).unwrap();
    vm.take_patches();
    vm.poll().unwrap();
    assert!(shown(&vm.take_patches(), "11"));
}

/// Requires unconditional listener directive syntax and inline listener syntax to emit identical
/// bytecode.
#[test]
fn unconditional_directive_matches_inline_bytecode() {
    let r = registry();
    let inline = compiler::compile_with_registry(&["component Main() {\n\tfn f() {}\n\tviewnml {\n\t\t<button on:click={f}>Open</button>\n\t}\n}\n"], false, &[], &r).unwrap();
    let block = compiler::compile_with_registry(&["component Main() {\n\tfn f() {}\n\tviewnml {\n\t\t<button><on:click={f}/>Open</button>\n\t}\n}\n"], false, &[], &r).unwrap();
    assert_eq!(
        binary::encode(&inline).unwrap(),
        binary::encode(&block).unwrap()
    );
}

/// Checks a conditional listener in a keyed range exposes only the selected row and passes that
/// row's lexical value.
#[test]
fn conditional_event_inside_keyed_component_keeps_lexical_arguments() {
    let mut vm = make(
        r#"component Main() {
	state int[] rows = int[]{1, 2};
	state int count = 0;
	fn add(int n) {
		count = count + n;
	}
	viewnml {
		<column><for each={rows} as="row" key={row}><button><if when={row==2}><on:click={add(row)}/></if>{row}</button></for><text>{count}</text></column>
	}
}
"#,
        &[],
        &registry(),
    );
    vm.mount().unwrap();
    let b = vm.take_patches();
    let ids = buttons(&b);
    assert_eq!(ids.len(), 1);
    click(&mut vm, b.generation, ids[0]).unwrap();
    assert!(shown(&vm.take_patches(), "2"));
}

/// Staged events are bounded by memory and fuel rather than a fixed count.
#[test]
fn event_burst_above_old_count_limit() {
    let source = format!(
        r#"
component Child() {{
	event changed(int arg0);
	fn send() {{
{}	}}
	viewnml {{
		<button on:click={{send}}/>
	}}
}}
component Main() {{
	state int n = 0;
	fn change(int value) {{
		n = n + value;
	}}
	viewnml {{
		<column><text>{{n}}</text><Child on:changed={{change}}/></column>
	}}
}}
"#,
        "\t\temit changed(1);\n".repeat(40)
    );
    let mut vm = make(&source, &[], &registry());
    vm.mount().unwrap();
    let batch = vm.take_patches();
    click(&mut vm, batch.generation, buttons(&batch)[0]).unwrap();
    vm.take_patches();
    for n in 1..=40 {
        assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
        assert!(shown(&vm.take_patches(), &n.to_string()));
    }
    assert_eq!(vm.poll().unwrap(), None);
}
