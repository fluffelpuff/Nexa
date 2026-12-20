//! Runtime event queues, asynchronous tasks, bindings and component lifecycle.

use nexa::{
    binary, contracts,
    ui::{Batch, Patch},
    vm::{Execution, Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};

/// Constructs a validated identifier from `n` (`u128`) and returns its `Id`.
fn id(n: u128) -> Id {
    Id::new(n).unwrap()
}

/// Combines the embedded UI contract with function declarations from the host contract,
/// returning a `contracts::Registry`.
fn registry() -> contracts::Registry {
    let mut text = include_str!("fixtures/ui.rows").to_owned();
    text.push('\n');
    for line in include_str!("fixtures/host.rows")
        .lines()
        .filter(|l| l.starts_with("function "))
    {
        text.push_str(line);
        text.push('\n');
    }
    contracts::parse(&text).unwrap()
}

/// Compiles `src` (`&str`) as an application with the combined registry and returns a `Module`.
fn module(src: &str) -> Module {
    compiler::compile_with_registry(&[src], false, &[], &registry()).unwrap()
}

/// Compiles `src` (`&str`), checks NXBC round-trip equality and returns a fresh linked `Vm`.
fn vm(src: &str) -> Vm {
    let m = module(src);
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    Vm::new_with_capabilities(
        Program::link_with_registry(&bytes, &[], &registry()).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap()
}

/// Constructs a validated string `Value` from `s` (`&str`).
fn txt(s: &str) -> Value {
    Value::text(s).unwrap()
}

/// Returns `bool` indicating whether batch `b` (`&Batch`) contains a set patch for `node`
/// (`u16`), `property` (`u128`) and text `value` (`&str`).
fn has(b: &Batch, node: u16, property: u128, value: &str) -> bool {
    b.patches.contains(&Patch::Set {
        node,
        property: id(property),
        value: txt(value),
    })
}

/// Dispatches the click event to node `node` (`u16`) in generation `g` (`u64`) of mutable VM
/// `v` (`&mut Vm`). Returns `Execution` and may change VM state or start a host request.
fn click(v: &mut Vm, g: u64, node: u16) -> Execution {
    v.dispatch(
        g,
        node,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap()
}

/// Extracts the host request sequence number (`u64`) from `e` (`Execution`); panics if it is
/// not awaiting a host response.
fn seq(e: Execution) -> u64 {
    let Execution::AwaitingHost(r) = e else {
        panic!("expected host await")
    };
    r.sequence
}
const DEMO: &str = include_str!("fixtures/runtime.nxsh");

/// Checks nested two-way bindings and independent completion of concurrent asynchronous event
/// handlers.
#[test]
fn two_way_nested_binding_and_concurrent_awaits() {
    let mut v = vm(DEMO);
    v.mount().unwrap();
    let b = v.take_patches();
    let g = b.generation;
    assert!(has(
        &b,
        1,
        nexa::contracts::property_id("text", "text").get(),
        "Status: mounted"
    ));
    assert!(has(
        &b,
        9,
        nexa::contracts::property_id("text", "text").get(),
        "Ticks: 1"
    ));
    v.dispatch(
        g,
        2,
        nexa::contracts::component_event_id("input", "change"),
        &[txt("Ada")],
    )
    .unwrap();
    let b = v.take_patches();
    assert!(has(
        &b,
        2,
        nexa::contracts::property_id("input", "value").get(),
        "Ada"
    ));
    assert!(has(
        &b,
        3,
        nexa::contracts::property_id("text", "text").get(),
        "Name: Ada"
    ));
    let a = seq(click(&mut v, g, 4));
    let b = v.take_patches();
    assert!(has(
        &b,
        5,
        nexa::contracts::property_id("text", "text").get(),
        "Requests: 1"
    ));
    let c = seq(click(&mut v, g, 4));
    assert_ne!(a, c);
    assert!(has(
        &v.take_patches(),
        5,
        nexa::contracts::property_id("text", "text").get(),
        "Requests: 2"
    ));
    assert_eq!(v.pending_requests(), vec![a, c]);
    assert!(v.resume(a, Some(txt("invalid"))).is_err());
    assert_eq!(v.pending_requests(), vec![a, c]);
    v.resume(c, Some(Value::Int(4))).unwrap();
    assert!(has(
        &v.take_patches(),
        6,
        nexa::contracts::property_id("text", "text").get(),
        "Result: 4"
    ));
    v.resume(a, Some(Value::Int(2))).unwrap();
    assert!(has(
        &v.take_patches(),
        6,
        nexa::contracts::property_id("text", "text").get(),
        "Result: 2"
    ));
    assert!(v.pending_requests().is_empty());
    assert!(v.resume(a, Some(Value::Int(2))).is_err());
    let d = seq(click(&mut v, g, 4));
    assert!(has(
        &v.take_patches(),
        5,
        nexa::contracts::property_id("text", "text").get(),
        "Requests: 3"
    ));
    v.reject(d).unwrap();
    assert!(v.take_patches().patches.is_empty());
    let e = seq(click(&mut v, g, 4));
    assert!(has(
        &v.take_patches(),
        5,
        nexa::contracts::property_id("text", "text").get(),
        "Requests: 4"
    ));
    v.unmount().unwrap();
    assert!(v.pending_requests().is_empty());
    v.take_patches();
    assert!(v.resume(e, Some(Value::Int(8))).is_err());
}

/// Checks timer behavior across lifecycle transitions, component removal and remounting.
#[test]
fn timers_lifecycle_pause_removal_and_remount() {
    let mut v = vm(DEMO);
    v.mount().unwrap();
    let g = v.take_patches().generation;
    v.advance_time(999).unwrap();
    assert!(v.poll().unwrap().is_none());
    v.advance_time(1).unwrap();
    assert!(v.poll().unwrap().is_some());
    assert!(has(
        &v.take_patches(),
        9,
        nexa::contracts::property_id("text", "text").get(),
        "Ticks: 2"
    ));
    v.advance_time(500).unwrap();
    assert!(v.poll().unwrap().is_some());
    assert!(has(
        &v.take_patches(),
        1,
        nexa::contracts::property_id("text", "text").get(),
        "Status: once"
    ));
    assert!(v.poll().unwrap().is_none());
    v.suspend_view().unwrap();
    assert!(has(
        &v.take_patches(),
        1,
        nexa::contracts::property_id("text", "text").get(),
        "Status: suspended"
    ));
    v.advance_time(20_000).unwrap();
    assert!(v.poll().unwrap().is_none());
    assert!(v
        .dispatch(
            g,
            7,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    v.resume_view().unwrap();
    let b = v.take_patches();
    assert!(has(
        &b,
        1,
        nexa::contracts::property_id("text", "text").get(),
        "Status: resumed"
    ));
    assert!(has(
        &b,
        9,
        nexa::contracts::property_id("text", "text").get(),
        "Ticks: 3"
    ));
    v.advance_time(500).unwrap();
    assert!(v.poll().unwrap().is_some());
    assert!(has(
        &v.take_patches(),
        9,
        nexa::contracts::property_id("text", "text").get(),
        "Ticks: 4"
    ));
    v.advance_time(100_000).unwrap();
    assert!(v.poll().unwrap().is_some());
    assert!(has(
        &v.take_patches(),
        9,
        nexa::contracts::property_id("text", "text").get(),
        "Ticks: 5"
    ));
    assert!(v.poll().unwrap().is_none());
    click(&mut v, g, 7);
    let b = v.take_patches();
    assert!(b.patches.contains(&Patch::Remove { node: 9 }));
    assert!(b.patches.contains(&Patch::Remove { node: 8 }));
    assert!(!b.patches.contains(&Patch::Clear));
    let next = b.generation;
    v.advance_time(10_000).unwrap();
    assert!(v.poll().unwrap().is_none());
    click(&mut v, next, 7);
    let b = v.take_patches();
    assert!(has(
        &b,
        9,
        nexa::contracts::property_id("text", "text").get(),
        "Ticks: 1"
    ));
    v.advance_time(1000).unwrap();
    assert!(v.poll().unwrap().is_some());
    assert!(has(
        &v.take_patches(),
        9,
        nexa::contracts::property_id("text", "text").get(),
        "Ticks: 2"
    ));
}

/// Checks that removing a component cancels its pending host request and prevents stale
/// completion.
#[test]
fn component_await_cancelled_when_owner_removed() {
    let src = r#"@use demo "demo"
component Child() {
	state int n = 0;
	async fn load() {
		n = await demo::Double(5);
	}
	viewnml {
		<button on:click={load}>Load</button>
	}
}
component Main() {
	state bool visible = true;
	fn toggle() {
		visible = !visible;
	}
	viewnml {
		<column><button on:click={toggle}>Toggle</button><if when={visible}><Child/></if></column>
	}
}
"#;
    let mut v = vm(src);
    v.mount().unwrap();
    let g = v.take_patches().generation;
    let request = seq(click(&mut v, g, 2));
    v.take_patches();
    click(&mut v, g, 1);
    v.take_patches();
    assert!(v.pending_requests().is_empty());
    assert!(v.resume(request, Some(Value::Int(10))).is_err());
}

/// Checks ordered queued-event processing and mount/unmount callbacks across repeated mounting.
#[test]
fn queued_events_and_lifecycle_order() {
    let src = r#"state int closed = 0;
export fn Closed() int {
	return closed;
}
component Main() {
	state int n = 0;
	on mount {
		n++;
	}
	on unmount {
		closed++;
	}
	fn clicker() {
		n++;
	}
	viewnml {
		<column><text>{n}</text><button on:click={clicker}/></column>
	}
}
"#;
    let mut v = vm(src);
    v.mount().unwrap();
    let b = v.take_patches();
    let g = b.generation;
    assert!(has(
        &b,
        1,
        nexa::contracts::property_id("text", "text").get(),
        "1"
    ));
    for _ in 0..2 {
        v.enqueue_event(
            g,
            2,
            nexa::contracts::component_event_id("button", "click"),
            &[],
        )
        .unwrap();
    }
    assert!(v.poll().unwrap().is_some());
    assert!(has(
        &v.take_patches(),
        1,
        nexa::contracts::property_id("text", "text").get(),
        "2"
    ));
    assert!(v.poll().unwrap().is_some());
    assert!(has(
        &v.take_patches(),
        1,
        nexa::contracts::property_id("text", "text").get(),
        "3"
    ));
    assert!(v.poll().unwrap().is_none());
    v.unmount().unwrap();
    v.take_patches();
    assert_eq!(v.invoke("Closed", &[]).unwrap(), Some(Value::Int(1)));
    v.mount().unwrap();
    assert!(has(
        &v.take_patches(),
        1,
        nexa::contracts::property_id("text", "text").get(),
        "4"
    ));
}

/// Rejects invalid await, timer, lifecycle and binding syntax and independently verifies forged
/// asynchronous handler metadata.
#[test]
fn invalid_syntax_and_forged_async_metadata_rejected() {
    for src in [
        "@use demo \"demo\"\nexport fn Evaluate() int {\n\treturn await demo::Double(1);\n}\n",
        "@use demo \"demo\"\nexport async fn Evaluate() int {\n\treturn demo::Double(1);\n}\n",
        "async fn f() int {\n\treturn 1;\n}\nexport fn Evaluate() int {\n\treturn f();\n}\n",
        "component Main() {\n\ttimer every 0 {}\n\tviewnml {\n\t\t<text>x</text>\n\t}\n}\n",
        "@use demo \"demo\"\ncomponent Main() {\n\ton mount {\n\t\tdemo::Notify(1);\n\t}\n\tviewnml {\n\t\t<text>x</text>\n\t}\n}\n",
        "component C(string name) {\n\tviewnml {\n\t\t<input bind:value={name}/>\n\t}\n}\ncomponent Main() {\n\tviewnml {\n\t\t<C name=\"x\"/>\n\t}\n}\n",
        "component Main() {\n\tviewnml {\n\t\t<input bind:value={\"x\"}/>\n\t}\n}\n",
    ] {
        assert!(compiler::compile_with_registry(&[src], false, &[], &registry()).is_err(), "accepted {src}");
    }
    let mut m = module(DEMO);
    let id = m.ui.as_ref().unwrap().timers[0].handler;
    m.functions
        .iter_mut()
        .find(|f| f.id == id)
        .unwrap()
        .asynchronous = false;
    assert!(verifier::verify(&m).is_err());
}

#[test]
fn timer_interval_uses_full_wire_range() {
    let source = r#"component Main() {
	state int ticks = 0;
	timer after 4294967295 {
		ticks++;
	}
	viewnml {
		<text>{ticks}</text>
	}
}
"#;
    let mut machine = vm(source);
    machine.mount().unwrap();
    machine.take_patches();
    machine.advance_time(u32::MAX - 1).unwrap();
    assert!(machine.poll().unwrap().is_none());
    machine.advance_time(1).unwrap();
    assert!(machine.poll().unwrap().is_some());
    assert!(has(
        &machine.take_patches(),
        0,
        nexa::contracts::property_id("text", "text").get(),
        "1"
    ));
    assert!(machine.poll().unwrap().is_none());
    machine.advance_time(u32::MAX).unwrap();
    assert!(machine.poll().unwrap().is_none());
    let invalid = source.replace("4294967295", "4294967296");
    assert!(compiler::compile_with_registry(&[&invalid], false, &[], &registry()).is_err());
}

/// Lifecycle and reactive evaluation consume the same lifetime fuel as event tasks.
#[test]
fn shared_fuel_across_ui_and_async_continuations() {
    let mut v = vm(DEMO);
    v.set_shared_fuel_budget(Some(100_000));
    v.mount().unwrap();
    let after_mount = v.shared_fuel_remaining().unwrap();
    assert!(after_mount < 100_000);
    let g = v.take_patches().generation;
    let a = seq(click(&mut v, g, 4));
    let after_a = v.shared_fuel_remaining().unwrap();
    assert!(after_a < after_mount);
    v.take_patches();
    let b = seq(click(&mut v, g, 4));
    let after_b = v.shared_fuel_remaining().unwrap();
    assert!(after_b < after_a);
    v.take_patches();
    v.resume(b, Some(Value::Int(4))).unwrap();
    let after_resume = v.shared_fuel_remaining().unwrap();
    assert!(after_resume < after_b);
    v.take_patches();
    v.resume(a, Some(Value::Int(2))).unwrap();
    assert!(v.shared_fuel_remaining().unwrap() < after_resume);
    v.take_patches();

    let before_unmount = v.shared_fuel_remaining().unwrap();
    v.unmount().unwrap();
    assert!(v.shared_fuel_remaining().unwrap() < before_unmount);
}

/// Exhaustion in a lifecycle hook must not publish the failed mount or refund fuel.
#[test]
fn shared_fuel_exhaustion_during_mount() {
    let mut v = vm(DEMO);
    v.set_shared_fuel_budget(Some(1));
    assert!(v
        .mount()
        .unwrap_err()
        .contains("shared instruction budget exhausted"));
    assert_eq!(v.shared_fuel_remaining(), Some(0));
    assert!(!v.mounted());
    assert!(v.take_patches().patches.is_empty());
    v.set_shared_fuel_budget(None);
    v.mount().unwrap();
    let b = v.take_patches();
    assert!(has(
        &b,
        1,
        nexa::contracts::property_id("text", "text").get(),
        "Status: mounted"
    ));
}

/// Queued events, retained async continuations and undrained patches participate
/// in the same accounting pass and disappear when their owners release them.
#[test]
fn shared_memory_counts_scheduler_and_reactive_roots() {
    let mut v = vm(DEMO);
    v.mount().unwrap();
    let with_patches = v.shared_memory_used().unwrap();
    let g = v.take_patches().generation;
    let baseline = v.shared_memory_used().unwrap();
    assert!(baseline < with_patches);
    v.enqueue_event(
        g,
        4,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert_eq!(v.shared_memory_used().unwrap(), baseline + 128);
    let pending = seq(v.poll().unwrap().unwrap());
    v.take_patches();
    let waiting = v.shared_memory_used().unwrap();
    v.reject(pending).unwrap();
    assert!(v.shared_memory_used().unwrap() < waiting);
}

/// Failed admission never publishes a candidate view or a second queue entry.
#[test]
fn shared_memory_admission_before_ui_and_queue_publication() {
    let mut reference = vm(DEMO);
    reference.mount().unwrap();
    let mounted_bytes = reference.shared_memory_used().unwrap();
    let mut v = vm(DEMO);
    let initial = v.shared_memory_used().unwrap();
    assert!(mounted_bytes > initial);
    v.set_shared_memory_budget(Some(mounted_bytes - 1)).unwrap();
    assert!(v
        .mount()
        .unwrap_err()
        .contains("shared logical memory budget exceeded"));
    assert!(!v.mounted());
    assert!(v.take_patches().patches.is_empty());
    assert_eq!(v.shared_memory_used().unwrap(), initial);
    v.set_shared_memory_budget(None).unwrap();
    v.mount().unwrap();
    let g = v.take_patches().generation;
    let baseline = v.shared_memory_used().unwrap();
    v.set_shared_memory_budget(Some(baseline + 128)).unwrap();
    v.enqueue_event(
        g,
        4,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert_eq!(v.shared_memory_used().unwrap(), baseline + 128);
    assert!(v
        .enqueue_event(
            g,
            4,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .unwrap_err()
        .contains("shared logical memory budget exceeded"));
    assert_eq!(v.shared_memory_used().unwrap(), baseline + 128);
    v.set_shared_memory_budget(None).unwrap();
    assert!(matches!(
        v.poll().unwrap(),
        Some(Execution::AwaitingHost(_))
    ));
}
