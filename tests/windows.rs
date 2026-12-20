//! Dynamic timers and multiple independently mounted windows.

use nexa::{
    ui::Patch,
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

/// Compiles and links the windows example with its UI contract, returning a fresh `Vm`.
fn vm() -> Vm {
    let r = contracts::parse(include_str!("fixtures/examples/ui.rows")).unwrap();
    let m = compiler::compile_with_registry(
        &[include_str!("../examples/windows/Main.nxsh")],
        false,
        &[],
        &r,
    )
    .unwrap();
    let b = binary::encode(&m).unwrap();
    Vm::new_with_capabilities(
        linker::Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap()
}

/// Checks dynamic timer start and cancellation, unique window handles, shared and local
/// updates, and rejection of a repeated close.
#[test]
fn dynamic_timer_and_multiple_windows() {
    let mut v = vm();
    v.mount().unwrap();
    let g = v.take_patches().generation;
    v.dispatch(
        g,
        2,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    v.take_patches();
    v.advance_time(1000).unwrap();
    assert!(v.poll().unwrap().is_some());
    assert!(v
        .take_patches()
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "Ticks: 1")));
    v.dispatch(
        g,
        3,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    v.take_patches();
    v.advance_time(1000).unwrap();
    assert!(v.poll().unwrap().is_none());
    let a = v.open_view(Id::symbol("component", "Inspector")).unwrap();
    v.take_patches();
    let b = v.open_view(Id::symbol("component", "Inspector")).unwrap();
    let g = v.take_patches().generation;
    let roots = v.view_roots();
    assert_eq!(roots.len(), 3);
    assert_ne!(a, b);
    let root = roots.iter().find(|(h, _)| *h == a).unwrap().1;
    v.dispatch(
        g,
        root + 2,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    let patches = v.take_patches();
    assert!(patches.patches.iter().any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "Shared: 1")));
    assert!(patches.patches.iter().any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "Local: 2")));
    v.close_view(a).unwrap();
    v.take_patches();
    assert_eq!(v.view_roots().len(), 2);
    assert!(v.close_view(a).is_err());
    v.unmount().unwrap();
    assert!(v.view_roots().is_empty());
}

/// Checks that a callback with an unsupported timer signature is rejected during compilation.
#[test]
fn rejects_invalid_timer_callback() {
    let r = contracts::parse(include_str!("fixtures/examples/ui.rows")).unwrap();
    assert!(compiler::compile_with_registry(&["component Main() {\n\tfn callback() {}\n\tfn start() {\n\t\tscheduleTimer(callback, 1, true);\n\t}\n\tviewnml {\n\t\t<button on:click={start}/>\n\t}\n}\n"], false, &[], &r).is_err());
}

#[test]
fn additional_windows_use_shared_render_budget() {
    let mut v = vm();
    v.mount().unwrap();
    v.take_patches();
    for _ in 0..16 {
        v.open_view(Id::symbol("component", "Inspector")).unwrap();
        v.take_patches();
    }
    assert_eq!(v.view_roots().len(), 17);
}
