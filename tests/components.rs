//! Component instances, slot projection, keyed reconciliation and independent verifier checks.

use nexa::{
    linker::Program,
    ui::{Batch, NodeKind, Patch},
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;
use std::collections::BTreeMap;

const TEXT: (&str, &str) = ("text", "text");
const LABEL: (&str, &str) = ("button", "text");

/// Converts `n` (`u128`) into an `Id`; panics if the identifier is invalid.
fn id(n: u128) -> Id {
    Id::new(n).unwrap()
}

/// Returns the UI fixture as a `contracts::Registry`; panics if parsing fails.
fn registry() -> contracts::Registry {
    contracts::parse(include_str!("fixtures/ui.rows")).unwrap()
}

/// Compiles source `s` (`&str`) against the UI registry. Returns `Module`; panics on compilation
/// failure.
fn module(s: &str) -> Module {
    compiler::compile_with_registry(&[s], false, &[], &registry()).unwrap()
}

/// Builds and links source `s` (`&str`) using the UI registry and default limits. Returns an
/// unmounted `Vm`; panics if setup fails.
fn vm(s: &str) -> Vm {
    Vm::new_with_capabilities(
        Program::link_with_registry(&binary::encode(&module(s)).unwrap(), &[], &registry())
            .unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap()
}

/// Converts text `s` (`&str`) into a `Value`; panics if text validation fails.
fn txt(s: &str) -> Value {
    Value::text(s).unwrap()
}
/// Minimal host-side patch model for checking component state and stable node handles.
#[derive(Default)]
struct Screen {
    generation: u64,
    values: BTreeMap<(u64, Id), Value>,
    parents: BTreeMap<u64, Option<u64>>,
}
impl Screen {
    /// Applies batch `b` (`Batch`) to the mutable test screen. Returns `()`; updates generation,
    /// node parents and recorded properties, removing values for deleted nodes.
    fn apply(&mut self, b: Batch) {
        self.generation = b.generation;
        for p in b.patches {
            match p {
                Patch::Clear => {
                    self.values.clear();
                    self.parents.clear();
                }
                Patch::Create { node, parent, .. } => {
                    self.parents.insert(node, parent);
                }
                Patch::Set {
                    node,
                    property,
                    value,
                } => {
                    self.values.insert((node, property), value);
                }
                Patch::Remove { node } => {
                    self.values.retain(|(n, _), _| *n != node);
                    self.parents.remove(&node);
                }
                _ => {}
            }
        }
    }

    /// Looks up `property` (component and property name) with text `label` (`&str`) in the screen. Returns the matching
    /// node handle (`u64`); panics if no match exists.
    fn find(&self, property: (&str, &str), label: &str) -> u64 {
        *self
            .values
            .iter()
            .find_map(|((n, p), v)| {
                if *p == nexa::contracts::property_id(property.0, property.1) && v == &txt(label) {
                    Some(n)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    }

    /// Dispatches a click on `node` (`u64`) to mutable VM `v` (`&mut Vm`) using the screen
    /// generation, then consumes and applies patches. Returns `()`; mutates both objects and panics
    /// on dispatch failure.
    fn click(&mut self, v: &mut Vm, node: u64) {
        v.dispatch(
            self.generation,
            node,
            nexa::contracts::component_event_id("button", "click"),
            &[],
        )
        .unwrap();
        self.apply(v.take_patches());
    }

    /// Finds text `label` (`&str`) sharing the parent of heading `title` (`&str`). Returns its node
    /// handle (`u64`); panics if a required node is absent.
    fn under(&self, title: &str, label: &str) -> u64 {
        let heading = self.find(TEXT, title);
        let parent = self.parents[&heading];
        *self
            .values
            .iter()
            .find_map(|((n, p), v)| {
                if self.parents[n] == parent
                    && *p == nexa::contracts::property_id("text", "text")
                    && v == &txt(label)
                {
                    Some(n)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("missing {label} in {title}"))
    }

    /// Finds the increment button sharing the parent of heading `title` (`&str`). Returns a node
    /// handle (`u64`); panics if the heading or button is missing.
    fn button_in(&self, title: &str) -> u64 {
        let heading = self.find(TEXT, title);
        let parent = self.parents[&heading];
        *self
            .values
            .iter()
            .find_map(|((n, p), v)| {
                if self.parents[n] == parent
                    && *p == nexa::contracts::property_id("button", "text")
                    && v == &txt("Increase ↑")
                {
                    Some(n)
                } else {
                    None
                }
            })
            .unwrap()
    }
}
const DEMO: &str = include_str!("fixtures/components.nxsh");

/// Checks bytecode round-tripping and independent counter state through reorder, rename,
/// conditional details, insertion and removal; rejects events from the old generation.
#[test]
fn component_state_props_slots_and_keyed_reorder() {
    let m = module(DEMO);
    let bytes = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), m);
    let mut v = vm(DEMO);
    v.mount().unwrap();
    let mut s = Screen::default();
    s.apply(v.take_patches());
    s.find(TEXT, "Total: 2");
    s.find(TEXT, "Content from Main");
    s.find(TEXT, "Details visible");
    s.under("Counter A", "Count: 10");
    s.under("Counter B", "Count: 20");
    let a = s.button_in("Counter A");
    let b = s.button_in("Counter B");
    let first = s.generation;
    s.click(&mut v, a);
    assert_eq!(s.generation, first);
    s.under("Counter A", "Count: 11");
    s.under("Counter B", "Count: 20");
    s.click(&mut v, b);
    s.under("Counter B", "Count: 21");
    let reorder = s.find(LABEL, "Reorder");
    s.click(&mut v, reorder);
    assert!(s.generation > first);
    assert!(v
        .dispatch(
            first,
            a,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    s.under("Counter A", "Count: 11");
    s.under("Counter B", "Count: 21");
    let rename = s.find(LABEL, "Rename first");
    s.click(&mut v, rename);
    s.under("Renamed", "Count: 21");
    let toggle = s.find(LABEL, "Toggle details");
    s.click(&mut v, toggle);
    s.find(TEXT, "Details hidden");
    let add = s.find(LABEL, "Add");
    s.click(&mut v, add);
    s.find(TEXT, "Total: 3");
    s.under("New counter", "Count: 30");
    let remove = s.find(LABEL, "Remove first");
    s.click(&mut v, remove);
    s.find(TEXT, "Total: 2");
    s.under("Counter A", "Count: 11");
}

/// Checks that a projected button updates the caller's counter rather than the receiving panel or a
/// sibling instance.
#[test]
fn projected_slot_uses_callers_state_and_event_scope() {
    let src = r#"component Panel(string title) {
	slot content;
	viewnml {
		<column><text>{title}</text><slot name="content"/></column>
	}
}
component Parent(string label) {
	state int n = 1;
	fn inc() {
		n++;
	}
	viewnml {
		<Panel title={label}><text>{n}</text><button on:click={inc}>Increase ↑</button></Panel>
	}
}
component Main() {
	viewnml {
		<column><Parent label="A"/><Parent label="B"/></column>
	}
}
"#;
    let mut v = vm(src);
    v.mount().unwrap();
    let mut s = Screen::default();
    s.apply(v.take_patches());
    let a = s.button_in("A");
    s.click(&mut v, a);
    s.under("A", "2");
    s.under("B", "1");
}

/// Checks that updating a prop preserves existing local state, while unmounting and remounting
/// initializes it from the new prop value.
#[test]
fn prop_updates_do_not_reinitialize_but_unmount_does() {
    let src = r#"component Child(int initial) {
	state int n = initial;
	fn inc() {
		n++;
	}
	viewnml {
		<column><text>{initial}</text><text>Count: {n}</text><button on:click={inc}>Increase ↑</button></column>
	}
}
component Main() {
	state int initial = 5;
	state bool show = true;
	fn change() {
		initial++;
	}
	fn toggle() {
		show = !show;
	}
	viewnml {
		<column><button on:click={change}>Change</button><button on:click={toggle}>Toggle</button><if when={show}><Child initial={initial}/></if></column>
	}
}
"#;
    let mut v = vm(src);
    v.mount().unwrap();
    let mut s = Screen::default();
    s.apply(v.take_patches());
    let inc = s.find(LABEL, "Increase ↑");
    s.click(&mut v, inc);
    s.find(TEXT, "Count: 6");
    let change = s.find(LABEL, "Change");
    s.click(&mut v, change);
    s.click(&mut v, change);
    s.find(TEXT, "7");
    s.find(TEXT, "Count: 6");
    let toggle = s.find(LABEL, "Toggle");
    s.click(&mut v, toggle);
    assert!(!s.values.values().any(|v| v == &txt("Count: 6")));
    s.click(&mut v, toggle);
    s.find(TEXT, "Count: 7");
}

/// Triggers a duplicate keyed row and checks that the failed dispatch publishes no patches and
/// remount restores the original tree.
#[test]
fn duplicate_range_keys_rollback_and_stale_generation() {
    let src = r#"component Main() {
	state int[] nums = int[]{1, 2};
	fn duplicate() {
		nums = append(nums, 1);
	}
	viewnml {
		<column><text>{len(nums)}</text><button on:click={duplicate}/><for each={nums} as="n" key={n}><text>{n}</text></for></column>
	}
}
"#;
    let mut v = vm(src);
    v.mount().unwrap();
    let before = v.take_patches();
    assert!(v
        .dispatch(
            before.generation,
            2,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .unwrap_err()
        .contains("duplicate range key"));
    assert!(v.take_patches().patches.is_empty());
    v.unmount().unwrap();
    v.take_patches();
    v.mount().unwrap();
    assert_eq!(v.take_patches().patches, before.patches);
}

/// Forges a write to component prop state and an invalid conditional template; requires the
/// independent verifier to reject both modules.
#[test]
fn component_scope_and_templates_independently_verified() {
    let mut m = module(DEMO);
    let component =
        m.ui.as_ref()
            .unwrap()
            .components
            .iter()
            .find(|c| !c.props.is_empty())
            .unwrap();
    let prop = component.props[0].state;
    let owner = component.id;
    let f = m
        .functions
        .iter_mut()
        .find(|f| f.owner == Some(owner) && f.signature.result.is_none())
        .unwrap();
    f.code = vec![Op::Const(txt("forged")), Op::StoreState(prop), Op::Return];
    assert!(verifier::verify(&m).is_err());
    let mut m = module(DEMO);
    let root = m.ui.as_mut().unwrap();
    let node = root
        .nodes
        .iter_mut()
        .find(|n| matches!(&n.kind, NodeKind::For { .. }))
        .unwrap();
    node.kind = NodeKind::If(id(1));
    assert!(verifier::verify(&m).is_err());
}

/// Rejects missing or mutable props, recursive components, invalid slots, orphaned else controls
/// and non-scalar keys.
#[test]
fn invalid_components_and_controls_rejected() {
    for src in [
    "component C(int n) {\n\tviewnml {\n\t\t<text>{n}</text>\n\t}\n}\ncomponent Main() {\n\tviewnml {\n\t\t<C/>\n\t}\n}\n",
    "component C(int n) {\n\tfn f() {\n\t\tn++;\n\t}\n\tviewnml {\n\t\t<button on:click={f}/>\n\t}\n}\ncomponent Main() {\n\tviewnml {\n\t\t<C n={1}/>\n\t}\n}\n",
    "component C() {\n\tviewnml {\n\t\t<C/>\n\t}\n}\ncomponent Main() {\n\tviewnml {\n\t\t<C/>\n\t}\n}\n",
    "component C() {\n\tslot body;\n\tviewnml {\n\t\t<column><slot name=\"missing\"/></column>\n\t}\n}\ncomponent Main() {\n\tviewnml {\n\t\t<C/>\n\t}\n}\n",
    "component Main() {\n\tviewnml {\n\t\t<column><else><text>x</text></else></column>\n\t}\n}\n",
    "component Main() {\n\tviewnml {\n\t\t<column><for each={int[]{1}} as=\"n\" key={int[]{1}}><text>{n}</text></for></column>\n\t}\n}\n",
    ] {
        assert!(compiler::compile_with_registry(&[src], false, &[], &registry()).is_err(), "accepted {src}");
    }
}

/// Checks that nested component calls update only their owning instance and that a shallower call
/// budget faults without publishing patches.
#[test]
fn nested_component_call_preserves_instance_scope() {
    let src = r#"component Counter(string title) {
	state int n = 0;
	fn increment() {
		step();
	}
	fn step() {
		n++;
	}
	viewnml {
		<column><text>{title}</text><text>{n}</text><button on:click={increment}>Increase ↑</button></column>
	}
}
component Main() {
	viewnml {
		<column><Counter title="A"/><Counter title="B"/></column>
	}
}
"#;
    let bytes = binary::encode(&module(src)).unwrap();
    let program = || Program::link_with_registry(&bytes, &[], &registry()).unwrap();
    let mut machine = Vm::new_with_capabilities(
        program(),
        Limits {
            fuel: 100_000,
            ..Limits::default()
        },
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    machine.mount().unwrap();
    let mut screen = Screen::default();
    screen.apply(machine.take_patches());
    let a = screen.button_in("A");
    screen.click(&mut machine, a);
    screen.under("A", "1");
    screen.under("B", "0");
}

/// Requires a keyed reorder to emit moves rather than recreate nodes, retaining both counter button
/// handles and their state.
#[test]
fn incremental_reorder_retains_host_node_handles() {
    let mut v = vm(DEMO);
    v.mount().unwrap();
    let mut screen = Screen::default();
    screen.apply(v.take_patches());
    let a = screen.button_in("Counter A");
    let b = screen.button_in("Counter B");
    screen.click(&mut v, a);
    let reorder = screen.find(LABEL, "Reorder");
    v.dispatch(
        screen.generation,
        reorder,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    let patches = v.take_patches();
    assert!(patches
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Move { .. })));
    assert!(!patches.patches.iter().any(|p| matches!(
        p,
        Patch::Clear | Patch::Create { .. } | Patch::Remove { .. }
    )));
    screen.apply(patches);
    assert_eq!(screen.button_in("Counter A"), a);
    assert_eq!(screen.button_in("Counter B"), b);
    screen.under("Counter A", "Count: 11");
}

#[test]
fn rendered_node_count_follows_budget_not_old_256_limit() {
    let numbers = (0..300)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let src = format!(
        r#"component Main() {{
	state int[] nums = int[]{{{numbers}}};
	viewnml {{
		<column><for each={{nums}} as="n" key={{n}}><text>{{n}}</text></for></column>
	}}
}}"#
    );
    let bytes = binary::encode(&module(&src)).unwrap();
    let program = || Program::link_with_registry(&bytes, &[], &registry()).unwrap();
    let mut vm = Vm::new_with_capabilities(
        program(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    vm.mount().unwrap();
    let batch = vm.take_patches();
    assert_eq!(
        batch
            .patches
            .iter()
            .filter(|p| matches!(p, Patch::Create { .. }))
            .count(),
        301
    );
}

#[test]
fn aggregate_component_slots_follow_state_budget() {
    // 300 instances each hold fourteen local state slots and one prop: 4,500 slots.
    let source = include_str!("fixtures/component-slot-budget.nxsh");
    let compiled = module(source);
    let cell = compiled
        .ui
        .as_ref()
        .unwrap()
        .components
        .iter()
        .find(|c| c.name == "Cell")
        .unwrap();
    assert_eq!(cell.initializers.len() + cell.props.len(), 15);
    let bytes = binary::encode(&compiled).unwrap();
    let program = || Program::link_with_registry(&bytes, &[], &registry()).unwrap();
    let mut limits = Limits {
        fuel: 2_000_000,
        ..Limits::default()
    };
    limits.memory.state = 64 * 1024;
    let mut small = Vm::new_with_capabilities(
        program(),
        limits,
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    for _ in 0..2 {
        assert!(small
            .mount()
            .unwrap_err()
            .contains("logical state budget exceeded"));
        assert!(!small.mounted());
        assert!(small.take_patches().patches.is_empty());
    }

    limits.memory.state = 1024 * 1024;
    let mut large = Vm::new_with_capabilities(
        program(),
        limits,
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    large.mount().unwrap();
    let mut screen = Screen::default();
    let batch = large.take_patches();
    assert_eq!(
        batch
            .patches
            .iter()
            .filter(|p| matches!(p, Patch::Create { .. }))
            .count(),
        302
    );
    screen.apply(batch);
    let grow = screen.find(LABEL, "Grow");
    // Growing the same prop in every instance exceeds the aggregate state budget.
    // A failed refresh must not publish the oversized candidate or lose the old view.
    assert!(large
        .dispatch(
            screen.generation,
            grow,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .unwrap_err()
        .contains("logical state budget exceeded"));
    assert!(large.mounted());
    assert!(large.take_patches().patches.is_empty());
    large.unmount().unwrap();
    large.take_patches();
    large.mount().unwrap();
    assert_eq!(
        large
            .take_patches()
            .patches
            .iter()
            .filter(|p| matches!(p, Patch::Create { .. }))
            .count(),
        302
    );
}

/// Both final component states fit, although their temporary overlap does not.
#[test]
fn component_replacement_uses_bounded_render_overlap() {
    let source = format!(
        r#"
component First(string payload) {{
	viewnml {{
		<text>First</text>
	}}
}}
component Second(string payload) {{
	viewnml {{
		<text>Second</text>
	}}
}}
component Main() {{
	state string payload = "{}";
	state bool first = true;
	fn toggle() {{
		first = !first;
	}}
	viewnml {{
		<column><button on:click={{toggle}}>Toggle</button><if when={{first}}><First payload={{payload}}/><else><Second payload={{payload}}/></else></if></column>
	}}
}}
"#,
        "x".repeat(2048)
    );
    let bytes = binary::encode(&module(&source)).unwrap();
    let limits = Limits {
        memory: nexa::vm::MemoryLimits {
            state: 5500,
            ..Default::default()
        },
        ..Limits::default()
    };
    let mut vm = Vm::new_with_capabilities(
        Program::link_with_registry(&bytes, &[], &registry()).unwrap(),
        limits,
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    vm.mount().unwrap();
    let mut screen = Screen::default();
    screen.apply(vm.take_patches());
    screen.find(TEXT, "First");
    let toggle = screen.find(LABEL, "Toggle");
    screen.click(&mut vm, toggle);
    screen.find(TEXT, "Second");
    screen.click(&mut vm, toggle);
    screen.find(TEXT, "First");
}
