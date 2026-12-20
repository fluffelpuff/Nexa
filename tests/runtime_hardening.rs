//! Regression tests for cancellation, window scheduling, reactive dependencies and resource limits.

use nexa::{
    ui::Patch,
    vm::{Execution, Limits, Vm},
    *,
};
use nexa_compiler::compiler;

/// Parses `contract` (`&str`), compiles `src` (`&str`) and returns a linked `Vm` with default
/// limits.
fn vm(src: &str, contract: &str) -> Vm {
    let r = contracts::parse(contract).unwrap();
    let m = compiler::compile_with_registry(&[src], false, &[], &r).unwrap();
    let bytes = binary::encode(&m).unwrap();
    Vm::new_with_capabilities(
        linker::Program::link_with_registry(&bytes, &[], &r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap()
}
const UI: &str = include_str!("fixtures/examples/ui.rows");
const CANCEL: &str = include_str!("fixtures/task-cancel.nxsh");
const CONTRACT: &str = include_str!("fixtures/task-cancel.rows");

/// Extracts the request sequence (`u64`) from `e` (`Execution`); panics unless it is awaiting a
/// host response.
fn pending(e: Execution) -> u64 {
    match e {
        Execution::AwaitingHost(r) => r.sequence,
        _ => panic!("expected pending host request"),
    }
}

/// Checks that failed cancellation rolls back, committed cancellation invalidates old requests
/// and later callbacks can still complete.
#[test]
fn guest_cancels_waiting_callback_transactionally() {
    let mut v = vm(CANCEL, CONTRACT);
    v.mount().unwrap();
    let g = v.take_patches().generation;
    let a = pending(
        v.dispatch(
            g,
            1,
            nexa::contracts::component_event_id("button", "click"),
            &[],
        )
        .unwrap(),
    );
    v.take_patches();
    let b = pending(
        v.dispatch(
            g,
            1,
            nexa::contracts::component_event_id("button", "click"),
            &[],
        )
        .unwrap(),
    );
    v.take_patches();
    assert_eq!(v.pending_requests(), vec![a, b]);
    assert!(v
        .dispatch(
            g,
            3,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    assert_eq!(v.pending_requests(), vec![a, b]); // failing cancel turn rolls back
    v.dispatch(
        g,
        2,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    v.take_patches();
    assert!(v.pending_requests().is_empty());
    assert!(v.resume(a, Some(Value::Int(42))).is_err());
    assert!(v.resume(b, Some(Value::Int(42))).is_err());
    let c = pending(
        v.dispatch(
            g,
            1,
            nexa::contracts::component_event_id("button", "click"),
            &[],
        )
        .unwrap(),
    );
    v.take_patches();
    v.resume(c, Some(Value::Int(42))).unwrap();
    assert!(v
        .take_patches()
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "Result: 42")));
}

/// Checks that suspending a window freezes its own timers and rejects its events without
/// stopping the root window's timers.
#[test]
fn window_suspension_freezes_only_its_timers() {
    let src = r#"component Main() {
	state int ticks = 0;
	timer every 1000 {
		ticks++;
	}
	viewnml {
		<text>{ticks}</text>
	}
}
export component Inspector() {
	state int ticks = 0;
	on suspend {
		ticks = 10;
	}
	on resume {
		ticks++;
	}
	timer every 1000 {
		ticks++;
	}
	fn bump() {
		ticks++;
	}
	viewnml {
		<column><text>{ticks}</text><button on:click={bump}/></column>
	}
}
"#;
    let mut v = vm(src, UI);
    v.mount().unwrap();
    v.take_patches();
    let w = v.open_view(Id::symbol("component", "Inspector")).unwrap();
    let g = v.take_patches().generation;
    let node = v.view_roots().iter().find(|(h, _)| *h == w).unwrap().1;
    v.advance_time(500).unwrap();
    v.suspend_window(w).unwrap();
    assert!(v
        .take_patches()
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "10")));
    assert!(v
        .dispatch(
            g,
            node + 2,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    v.advance_time(1000).unwrap();
    assert!(v.poll().unwrap().is_some());
    v.take_patches();
    assert!(v.poll().unwrap().is_none());
    v.resume_window(w).unwrap();
    assert!(v
        .take_patches()
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "11")));
    v.advance_time(499).unwrap();
    assert!(v.poll().unwrap().is_none());
    v.advance_time(1).unwrap();
    assert!(v.poll().unwrap().is_some());
    v.take_patches();
    assert!(v.poll().unwrap().is_some());
    v.take_patches();
    assert!(v.poll().unwrap().is_none());
    v.suspend_window(w).unwrap();
    v.take_patches();
    v.close_view(w).unwrap();
    v.take_patches();
    assert!(v.resume_window(w).is_err());
}

/// Checks that changing unused fields or collection elements emits no patch, while observed
/// elements and branch conditions update the UI.
#[test]
fn reactive_branch_and_collection_projection() {
    let src = r#"struct Pair {
	int left;
	int right;
}
component Main() {
	state Pair item = Pair(1, 2);
	state int[] values = int[]{3, 4};
	state bool first = true;
	fn right() {
		item.right = item.right + 1;
	}
	fn switchSide() {
		first = !first;
	}
	fn otherIndex() {
		values[1] = 9;
	}
	fn firstIndex() {
		values[0] = 8;
	}
	viewnml {
		<column><text>{first && item.left == 1}</text><text>{values[0]}</text><button on:click={right}/><button on:click={switchSide}/><button on:click={otherIndex}/><button on:click={firstIndex}/></column>
	}
}
"#;
    let mut v = vm(src, UI);
    v.mount().unwrap();
    let g = v.take_patches().generation;
    v.dispatch(
        g,
        3,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert!(v.take_patches().patches.is_empty());
    v.dispatch(
        g,
        5,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert!(v.take_patches().patches.is_empty());
    v.dispatch(
        g,
        6,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert!(v
        .take_patches()
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "8")));
    v.dispatch(
        g,
        4,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert!(v
        .take_patches()
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "false")));
}

/// Checks that reactive indexed access observes both the selected index and its value, ignoring
/// unselected element changes.
#[test]
fn reactive_dynamic_index_observes_key_and_selected_value() {
    let src = r#"component Main() {
	state int[] items = int[]{10, 20};
	state int selected = 0;
	fn updateOther() {
		items[1] = 30;
	}
	fn changeKey() {
		selected = 1;
	}
	fn updateSelected() {
		items[1] = 42;
	}
	viewnml {
		<column><text>{items[selected]}</text><button on:click={updateOther}/><button on:click={changeKey}/><button on:click={updateSelected}/></column>
	}
}
"#;
    let mut v = vm(src, UI);
    v.mount().unwrap();
    let g = v.take_patches().generation;
    v.dispatch(
        g,
        2,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert!(v.take_patches().patches.is_empty());
    v.dispatch(
        g,
        3,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert!(v
        .take_patches()
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "30")));
    v.dispatch(
        g,
        4,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert!(v
        .take_patches()
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "42")));
}

/// Checks that oversized aggregate argument frames fail the resource budget and leave the VM
/// able to execute a subsequent small call.
#[test]
fn oversized_native_frame_arguments_rejected_before_local_initialization() {
    use std::sync::Arc;
    let parameters = (0..64)
        .map(|i| format!("string[] a{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!("export fn Large({parameters}) int {{\n\treturn 1;\n}}\nexport fn Small() int {{\n\treturn 42;\n}}\ncomponent Main() {{\n\tviewnml {{\n\t\t<text>OK</text>\n\t}}\n}}\n");
    let r = contracts::parse(UI).unwrap();
    let m = compiler::compile_with_registry(&[&source], false, &[], &r).unwrap();
    let large = m.functions.iter().find(|f| f.name == "Large").unwrap().id;
    let small = m.functions.iter().find(|f| f.name == "Small").unwrap().id;
    let bytes = binary::encode(&m).unwrap();
    let mut limits = Limits::default();
    limits.memory.task = 4 * 1024 * 1024;
    let mut v = Vm::new(
        linker::Program::link_with_registry(&bytes, &[], &r).unwrap(),
        limits,
    )
    .unwrap();
    let item = Value::String(Arc::from("x".repeat(4096)));
    let arg = Value::Sequence(Type::Slice(Arc::new(Type::String)), vec![item; 16].into());
    arg.validate().unwrap();
    // Individually valid values can still exceed the aggregate frame budget.
    assert!(v
        .start(large, &vec![arg.clone(); 64])
        .unwrap_err()
        .contains("frame value budget"));
    assert_eq!(
        v.start(small, &[]).unwrap(),
        Execution::Completed(Some(Value::Int(42)))
    );
    let mut unlimited = Vm::new(
        linker::Program::link_with_registry(&bytes, &[], &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(
        unlimited.start(large, &vec![arg; 64]).unwrap(),
        Execution::Completed(Some(Value::Int(1)))
    );
}
