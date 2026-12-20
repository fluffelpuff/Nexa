//! Shared store state and persistent snapshot validation.

use nexa::{
    linker::Program,
    ui::Patch,
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

/// Compiles the store fixture, checks storage declarations and binary round-tripping, and
/// returns a fresh linked `Vm`.
fn make() -> Vm {
    let r = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let m = compiler::compile_with_registry(&[include_str!("fixtures/store.nxsh")], false, &[], &r)
        .unwrap();
    assert_eq!(
        m.states
            .iter()
            .filter(|s| s.storage == Storage::Store)
            .count(),
        1
    );
    assert_eq!(
        m.states
            .iter()
            .filter(|s| s.storage == Storage::Persist)
            .count(),
        1
    );
    let b = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&b).unwrap(), m);
    Vm::new_with_capabilities(
        Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap()
}

/// Counts string-valued set patches in `b` (`&ui::Batch`) that match `expected` (`&str`),
/// returning `usize`.
fn count(b: &ui::Batch, expected: &str) -> usize {
    b.patches
        .iter()
        .filter(|p| {
            matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == expected)
        })
        .count()
}

/// Checks shared versus local state updates, snapshot restore restrictions, rejection of
/// malformed snapshots and persistence across fresh VM instances.
#[test]
fn shared_store_and_persistent_restore() {
    let mut a = make();
    a.mount().unwrap();
    let first = a.take_patches();
    let button = first
        .patches
        .iter()
        .find_map(|p| match p {
            Patch::Listen { node, event }
                if *event == nexa::contracts::component_event_id("button", "click") =>
            {
                Some(*node)
            }
            _ => None,
        })
        .unwrap();
    a.dispatch(
        first.generation,
        button,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    let changed = a.take_patches();
    assert_eq!(count(&changed, "Shared: 1"), 2);
    assert_eq!(count(&changed, "Local: 1"), 1);
    assert_eq!(count(&changed, "Saved: 11"), 2);
    assert_eq!(count(&changed, "Total: 1"), 1);
    let data = a.persistent_snapshot().unwrap();
    assert!(a.restore_persistent(&data).is_err());
    let mut b = make();
    let before = b.persistent_snapshot().unwrap();
    // Reject trailing data before replacing any committed persistent state.
    let mut malformed = data.clone();
    malformed.push(0);
    assert!(b.restore_persistent(&malformed).is_err());
    assert_eq!(b.persistent_snapshot().unwrap(), before);
    b.restore_persistent(&data).unwrap();
    b.mount().unwrap();
    let fresh = b.take_patches();
    assert_eq!(count(&fresh, "Saved: 11"), 2);
    assert_eq!(count(&fresh, "Shared: 0"), 2);
    assert_eq!(count(&fresh, "Local: 0"), 2);
    assert_eq!(count(&fresh, "Total: 0"), 1);
}

/// Checks that persistence declarations are rejected in libraries and components.
#[test]
fn library_or_component_cannot_declare_persistence() {
    let r = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    assert!(
        compiler::compile_named(&["persist int n = 0;"], true, Some("store"), &[], &r).is_err()
    );
    assert!(compiler::compile_with_registry(
        &["component Main() {\n\tpersist int n = 0;\n\tviewnml {\n\t\t<text/>\n\t}\n}\n"],
        false,
        &[],
        &r
    )
    .is_err());
}

/// Checks that corrupting a persistence schema causes restore failure without changing the
/// existing snapshot.
#[test]
fn invalid_schema_does_not_mutate() {
    let mut v = make();
    let data = v.persistent_snapshot().unwrap();
    let mut bad = data.clone();
    bad[10] = b'x';
    assert!(v.restore_persistent(&bad).is_err());
    assert_eq!(v.persistent_snapshot().unwrap(), data);
}

/// Persistent snapshots may exceed the old aggregate file-size ceiling.
#[test]
fn persistent_snapshot_above_eight_mib() {
    let source = (0..129)
        .map(|i| format!("persist string saved{i} = \"\";\n"))
        .collect::<String>();
    let r = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let mut m = compiler::compile_with_registry(
        &[include_str!("fixtures/store.nxsh"), &source],
        false,
        &[],
        &r,
    )
    .unwrap();
    let text = "x".repeat(MAX_TEXT);
    for field in &mut m.states {
        if field.initial.ty() == Type::String {
            field.initial = Value::text(&text).unwrap();
        }
    }
    let b = binary::encode(&m).unwrap();
    let mut v = Vm::new_with_capabilities(
        Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    let snapshot = v.persistent_snapshot().unwrap();
    assert!(snapshot.len() > 8 * 1024 * 1024);
    v.restore_persistent(&snapshot).unwrap();
    assert_eq!(v.persistent_snapshot().unwrap(), snapshot);
}
