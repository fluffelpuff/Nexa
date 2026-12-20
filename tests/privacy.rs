//! Privacy signal lifecycle, sensitive UI metadata and host-side protection.

use nexa::{
    privacy::{PrivacyState, Signal},
    privacy_host::{self, PrivacyProvider, Protection, SensitiveContent},
    ui::Patch,
    vm::{Execution, Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};
use std::collections::BTreeMap;

/// Parses the embedded UI contract and returns a `contracts::Registry`.
fn reg() -> contracts::Registry {
    contracts::parse(include_str!("fixtures/ui.rows")).unwrap()
}

/// Compiles `src` (`&str`) with dependency bytes `libs` (`&[(String, Vec<u8>)]`), checks
/// encoding round-trip equality and returns a linked `Vm`.
fn make(src: &str, libs: &[(String, Vec<u8>)]) -> Vm {
    let r = reg();
    let m = compiler::compile_with_registry(&[src], false, libs, &r).unwrap();
    let b = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&b).unwrap(), m);
    Vm::new_with_capabilities(
        Program::link_with_registry(&b, libs, &r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap()
}

/// Constructs a `PrivacyState` with a provider present, visible and unlocked, using the
/// supplied `focused` (`Signal`) value.
fn state(focused: Signal) -> PrivacyState {
    PrivacyState {
        provider: true,
        focused,
        visible: Signal::Yes,
        screen_locked: Signal::No,
    }
}

/// Checks default privacy state, sensitive flags, coalesced notifications and suspended or
/// unmounted lifecycle behavior while preserving raw guest values.
#[test]
fn optional_provider_and_state_updates() {
    let mut vm = make(include_str!("fixtures/privacy.nxsh"), &[]);
    assert_eq!(vm.privacy_state(), PrivacyState::default());
    vm.mount().unwrap();
    let initial = vm.take_patches();
    let flags: BTreeMap<_, _> = initial
        .patches
        .iter()
        .filter_map(|p| {
            if let Patch::Create {
                node, sensitive, ..
            } = p
            {
                Some((*node, *sensitive))
            } else {
                None
            }
        })
        .collect();
    assert!(flags.values().any(|s| *s));
    assert!(!flags[&0]);
    assert!(initial.patches.iter().any(|p| matches!(p, Patch::Set {
        node,
        value: Value::String(s),
        ..
    }
    if flags[node] && s.as_ref() == "Private data")));
    // Raw values are unchanged without a provider. The renderer acts independently.
    vm.update_privacy(state(Signal::Yes));
    vm.update_privacy(state(Signal::No));
    assert_eq!(vm.privacy_state(), state(Signal::No));
    assert!(matches!(
        vm.poll().unwrap(),
        Some(Execution::Completed(None))
    ));
    let changes = vm.take_patches();
    assert!(changes.patches.iter().any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "Focus: 1")));
    assert!(changes.patches.iter().any(|p| matches!(p, Patch::Set {
        value: Value::String(s),
        ..
    }
    if s.as_ref() == "Privacy notifications: 1")));
    assert_eq!(vm.poll().unwrap(), None);
    vm.suspend_view().unwrap();
    vm.take_patches();
    vm.update_privacy(state(Signal::Yes));
    assert_eq!(vm.poll().unwrap(), None);
    vm.resume_view().unwrap();
    vm.take_patches();
    assert!(vm.poll().unwrap().is_some());
    vm.take_patches();
    vm.unmount().unwrap();
    vm.take_patches();
    vm.update_privacy(PrivacyState::default());
    assert_eq!(vm.poll().unwrap(), None);
}

/// Checks that privacy queries work before mounting and reflect an updated focus signal.
#[test]
fn privacy_state_queries_before_mount() {
    let mut v = make("@use privacy \"std/privacy\"\nexport fn Evaluate() int {\n\treturn privacy::Focused();\n}\n", &[]);
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(0)));
    v.update_privacy(state(Signal::No));
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(1)));
}

/// Checks that removing and recreating conditional UI and projecting slot content preserves
/// sensitivity metadata.
#[test]
fn dynamic_creation_and_slot_projection_keep_flags() {
    let mut v = make(include_str!("fixtures/privacy.nxsh"), &[]);
    v.mount().unwrap();
    let b = v.take_patches();
    let toggle = b
        .patches
        .iter()
        .find_map(|p| match p {
            Patch::Set {
                node,
                value: Value::String(s),
                ..
            } if s.as_ref() == "Toggle" => Some(*node),
            _ => None,
        })
        .unwrap();
    v.dispatch(
        b.generation,
        toggle,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    let removed = v.take_patches();
    assert!(removed
        .patches
        .iter()
        .any(|p| matches!(p, Patch::Remove { .. })));
    v.dispatch(
        removed.generation,
        toggle,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    let added = v.take_patches();
    assert!(added.patches.iter().any(|p| matches!(
        p,
        Patch::Create {
            sensitive: true,
            ..
        }
    )));
    assert!(!added.patches.iter().any(|p| matches!(
        p,
        Patch::Create {
            sensitive: false,
            ..
        }
    )));
}

/// Checks sensitivity propagation through linked component instances.
#[test]
fn library_components_inherit_sensitive() {
    let r = reg();
    let src = "export component Card() {\n\tviewnml {\n\t\t<column><text>Library secret</text></column>\n\t}\n}\n";
    let lib =
        binary::encode(&compiler::compile_named(&[src], true, Some("cards"), &[], &r).unwrap())
            .unwrap();
    let libs = vec![("cards".to_owned(), lib)];
    let mut v = make("@use cards \"cards\"\ncomponent Main() {\n\tviewnml {\n\t\t<column><cards::Card sensitive/></column>\n\t}\n}\n", &libs);
    v.mount().unwrap();
    let b = v.take_patches();
    assert_eq!(
        b.patches
            .iter()
            .filter(|p| matches!(
                p,
                Patch::Create {
                    sensitive: true,
                    ..
                }
            ))
            .count(),
        2
    );
}

/// Checks optional host-side protection and bounded sensitive-content handling independently of
/// guest state.
#[test]
fn host_policy_is_optional_and_bounded() {
    // Model a host policy separately from guest sensitivity metadata.
    struct Provider;
    impl PrivacyProvider for Provider {
        /// Applies the test provider policy to `c` (`&mut SensitiveContent`) using `s`
        /// (`PrivacyState`). Returns `()` and redacts content in place when concealment is
        /// required.
        fn protect(&self, c: &mut SensitiveContent, s: PrivacyState) {
            if s.should_conceal() {
                c.redact();
            }
        }
    }
    let s = state(Signal::No);
    assert_eq!(privacy_host::action(None, s, 1, true), Protection::Restore);
    assert_eq!(
        privacy_host::action(Some(&Provider), s, 1, false),
        Protection::Restore
    );
    assert_eq!(
        privacy_host::action(Some(&Provider), s, 1, true),
        Protection::Redact
    );
    let mut h = SensitiveContent::new(1);
    h.blur(255);
    assert_eq!(h.action(), Protection::Blur(64));
    h.pixelate(0);
    assert_eq!(h.action(), Protection::Pixelate(1));
    h.hide();
    assert_eq!(h.action(), Protection::Hide);
    h.restore();
    assert_eq!(h.action(), Protection::Restore);
    assert!(PrivacyState::decode(&[2, 0, 0, 0]).is_err());
    assert!(PrivacyState::decode(&[1, 3, 0, 0]).is_err());
    assert!(PrivacyState::decode(&[1, 0, 0]).is_err());
    assert_eq!(PrivacyState::decode(&s.encode()).unwrap(), s);
}

/// Rejects duplicate or dynamically bound sensitive attributes at compile time.
#[test]
fn compiler_rejects_dynamic_or_duplicate_sensitive_attribute() {
    let r = reg();
    for src in [
        "component Main() {\n\tviewnml {\n\t\t<text sensitive sensitive/>\n\t}\n}\n",
        "component Main() {\n\tviewnml {\n\t\t<text sensitive={false}/>\n\t}\n}\n",
    ] {
        assert!(compiler::compile_with_registry(&[src], false, &[], &r).is_err());
    }
}
