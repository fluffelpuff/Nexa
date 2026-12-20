//! UI patch generation, transactional rendering and independent validation.

use nexa::{
    linker::Program,
    ui::Patch,
    vm::{Execution, Limits, Vm},
    *,
};
use nexa_compiler::compiler;

/// Constructs a validated identifier from `n` (`u128`) and returns its `Id`.
fn id(n: u128) -> Id {
    Id::new(n).unwrap()
}

/// Parses the embedded UI contract and returns a `contracts::Registry`.
fn reg() -> contracts::Registry {
    contracts::parse(include_str!("fixtures/ui.rows")).unwrap()
}

/// Compiles application `src` (`&str`) using `r` (`&contracts::Registry`) and returns a
/// `Module`.
fn module(src: &str, r: &contracts::Registry) -> Module {
    compiler::compile_with_registry(&[src], false, &[], r).unwrap()
}

/// Compiles `src` (`&str`) using `r` (`&contracts::Registry`) and returns a fresh linked `Vm`.
fn vm(src: &str, r: &contracts::Registry) -> Vm {
    let b = binary::encode(&module(src, r)).unwrap();
    Vm::new_with_capabilities(
        Program::link_with_registry(&b, &[], r).unwrap(),
        Limits::default(),
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap()
}

/// Constructs a validated string `Value` from `s` (`&str`).
fn text(s: &str) -> Value {
    Value::text(s).unwrap()
}

/// Constructs a `Patch::Set` (`Patch`) for `node` (`u16`), property identifier `property`
/// (`u128`) and owned `value` (`Value`).
fn set(node: u16, property: u128, value: Value) -> Patch {
    Patch::Set {
        node,
        property: id(property),
        value,
    }
}
const SRC: &str = include_str!("fixtures/ui.nxsh");

/// Checks initial tree structure, precise dependent-property updates, patch draining and
/// suppression of unchanged input values.
#[test]
fn initial_tree_and_dependency_patches() {
    let mut v = vm(SRC, &reg());
    assert!(v
        .dispatch(
            1,
            3,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    v.mount().unwrap();
    let initial = v.take_patches();
    assert_eq!(initial.generation, 1);
    assert_eq!(
        initial
            .patches
            .iter()
            .filter(|p| matches!(p, Patch::Create { .. }))
            .count(),
        6
    );
    assert!(initial.patches.contains(&Patch::Create {
        node: 3,
        component: nexa::contracts::component_id("button"),
        parent: Some(0),
        slot: Some(nexa::contracts::slot_id("column", "content")),
        sensitive: false
    }));
    assert!(initial.patches.contains(&set(
        1,
        nexa::contracts::property_id("text", "text").get(),
        text("0")
    )));
    assert!(initial.patches.contains(&set(
        2,
        nexa::contracts::property_id("text", "text").get(),
        text("0")
    )));
    assert!(initial.patches.contains(&set(
        3,
        nexa::contracts::property_id("button", "text").get(),
        text("Increase ↑")
    )));
    assert_eq!(
        v.dispatch(
            1,
            3,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .unwrap(),
        Execution::Completed(None)
    );
    assert!(v
        .dispatch(
            1,
            3,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err()); // host must drain pending patches
    assert_eq!(
        v.take_patches().patches,
        vec![
            set(
                1,
                nexa::contracts::property_id("text", "text").get(),
                text("1")
            ),
            set(
                2,
                nexa::contracts::property_id("text", "text").get(),
                text("2")
            )
        ]
    );
    for i in 2..=5 {
        v.dispatch(
            1,
            3,
            nexa::contracts::component_event_id("button", "click"),
            &[],
        )
        .unwrap();
        let mut expected = vec![
            set(
                1,
                nexa::contracts::property_id("text", "text").get(),
                text(&i.to_string()),
            ),
            set(
                2,
                nexa::contracts::property_id("text", "text").get(),
                text(&(i * 2).to_string()),
            ),
        ];
        if i == 5 {
            expected.push(set(
                3,
                nexa::contracts::property_id("button", "disabled").get(),
                Value::Bool(true),
            ));
        }
        assert_eq!(v.take_patches().patches, expected);
    }
    v.dispatch(
        1,
        3,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert!(v.take_patches().patches.is_empty());
    v.dispatch(
        1,
        4,
        nexa::contracts::component_event_id("input", "change"),
        &[text("Hallo 🌍")],
    )
    .unwrap();
    assert_eq!(
        v.take_patches().patches,
        vec![
            set(
                4,
                nexa::contracts::property_id("input", "value").get(),
                text("Hallo 🌍")
            ),
            set(
                5,
                nexa::contracts::property_id("text", "text").get(),
                text("Hallo 🌍")
            )
        ]
    );
    v.dispatch(
        1,
        4,
        nexa::contracts::component_event_id("input", "change"),
        &[text("Hallo 🌍")],
    )
    .unwrap();
    assert!(v.take_patches().patches.is_empty());
}

/// Checks isolated VM state, invalid events and stale-generation rejection after unmounting and
/// remounting.
#[test]
fn isolated_views_and_generations() {
    let r = reg();
    let mut a = vm(SRC, &r);
    let mut b = vm(SRC, &r);
    a.mount().unwrap();
    b.mount().unwrap();
    let initial = b.take_patches();
    a.take_patches();
    assert!(a
        .dispatch(
            0,
            3,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    assert!(a
        .dispatch(
            1,
            99,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    assert!(a
        .dispatch(
            1,
            1,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    assert!(a
        .dispatch(
            1,
            4,
            nexa::contracts::component_event_id("input", "change"),
            &[Value::Int(1)]
        )
        .is_err());
    assert!(a.invoke("increment", &[]).is_err());
    a.dispatch(
        1,
        3,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    a.take_patches();
    assert!(b.take_patches().patches.is_empty());
    b.unmount().unwrap();
    assert_eq!(b.take_patches().patches, vec![Patch::Clear]);
    assert!(b
        .dispatch(
            1,
            3,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    b.mount().unwrap();
    let next = b.take_patches();
    assert_eq!(next.generation, 2);
    assert_eq!(next.patches, initial.patches);
    assert!(b
        .dispatch(
            1,
            3,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
}

/// Checks that a reactive division fault produces no committed patch and that remounting
/// renders the original state.
#[test]
fn reactive_fault_rolls_back_state_and_ui() {
    let r = reg();
    let mut v = vm("component Main() {\n\tstate int n = 2;\n\tfn fail() {\n\t\tn = 0;\n\t}\n\tviewnml {\n\t\t<column><text>{10 / n}</text><button on:click={fail}/> </column>\n\t}\n}\n", &r);
    v.mount().unwrap();
    let before = v.take_patches();
    assert!(v
        .dispatch(
            1,
            2,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    assert!(v.take_patches().patches.is_empty());
    v.unmount().unwrap();
    v.take_patches();
    v.mount().unwrap();
    assert_eq!(v.take_patches().patches, before.patches);
}

/// Checks that a suspended host call publishes no tentative UI state and that rejection or a
/// wrong response type cannot commit it.
#[test]
fn host_suspend_does_not_publish_uncommitted_state() {
    let mut r = reg();
    r.register_function(HostFunction {
        id: nexa::contracts::function_id("demo", "Read"),
        alias: "demo".into(),
        name: "Read".into(),
        signature: Signature {
            args: vec![],
            result: Some(Type::Int),
        },
    })
    .unwrap();
    let mut v = vm("@use demo \"demo\"\ncomponent Main() {\n\tstate int n = 0;\n\tfn update() {\n\t\tn = 1;\n\t\tn = demo::Read();\n\t}\n\tviewnml {\n\t\t<column><text>{n}</text><button on:click={update}/></column>\n\t}\n}\n", &r);
    v.mount().unwrap();
    v.take_patches();
    let Execution::AwaitingHost(req) = v
        .dispatch(
            1,
            2,
            nexa::contracts::component_event_id("button", "click"),
            &[],
        )
        .unwrap()
    else {
        panic!()
    };
    assert!(v.take_patches().patches.is_empty());
    assert!(v
        .dispatch(
            1,
            2,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_err());
    v.reject(req.sequence).unwrap();
    assert!(v.take_patches().patches.is_empty());
    let Execution::AwaitingHost(req) = v
        .dispatch(
            1,
            2,
            nexa::contracts::component_event_id("button", "click"),
            &[],
        )
        .unwrap()
    else {
        panic!()
    };
    assert!(v.resume(req.sequence, Some(text("wrong"))).is_err());
    assert!(v.take_patches().patches.is_empty());
    v.resume(req.sequence, Some(Value::Int(42))).unwrap();
    assert_eq!(
        v.take_patches().patches,
        vec![set(
            1,
            nexa::contracts::property_id("text", "text").get(),
            text("42")
        )]
    );
}

/// Rejects truncated bytecode, invalid tree relationships, unknown slots or properties and
/// forged state-changing bindings.
#[test]
fn malformed_ui_and_registry_mismatches() {
    let r = reg();
    let m = module(SRC, &r);
    let b = binary::encode(&m).unwrap();
    assert_eq!(binary::decode(&b).unwrap(), m);
    assert!(Program::link(&b, &[]).is_err());
    // Every truncated prefix must be rejected, including a partial header.
    for n in 0..b.len() {
        assert!(binary::decode(&b[..n]).is_err());
    }
    let mut bad = m.clone();
    bad.ui.as_mut().unwrap().nodes[1].parent = Some(1);
    assert!(verifier::verify(&bad).is_err());
    let mut bad = m.clone();
    bad.ui.as_mut().unwrap().nodes[1].slot = Some(id(999));
    assert!(binary::encode(&bad).is_err());
    let mut bad = m.clone();
    bad.ui.as_mut().unwrap().nodes[1].bindings[0].property = id(999);
    assert!(binary::encode(&bad).is_err());
    let mut bad = m.clone();
    let binding = bad.ui.as_ref().unwrap().nodes[1].bindings[0].function;
    let f = bad.functions.iter_mut().find(|f| f.id == binding).unwrap();
    f.code = vec![
        Op::Const(Value::Int(1)),
        Op::StoreState(0),
        Op::Const(text("bad")),
        Op::Return,
    ];
    assert!(verifier::verify(&bad).is_err());
    let mut bad = m.clone();
    bad.ui.as_mut().unwrap().nodes[3].listeners[0].handler = binding;
    assert!(verifier::verify(&bad).is_err());
}

/// Rejects invalid component contracts, attributes, handlers, view structure and cyclic
/// computed dependencies.
#[test]
fn compiler_rejects_bad_views_and_computed_cycles() {
    let r = reg();
    for src in [
        "component Main() {\n\tviewnml {\n\t\t<unknown/>\n\t}\n}\n", "component Main() {\n\tviewnml {\n\t\t<column bad={1}/>\n\t}\n}\n", "component Main() {\n\tviewnml {\n\t\t<column><text slot=\"missing\">{1}</text></column>\n\t}\n}\n",
        "component Main() {\n\tviewnml {\n\t\t<button disabled={1}/>\n\t}\n}\n", "component Main() {\n\tviewnml {\n\t\t<button disabled={true} disabled={false}/>\n\t}\n}\n",
        "component Main() {\n\tfn f(int n) {}\n\tviewnml {\n\t\t<button on:click={f}/>\n\t}\n}\n", "component Main() {\n\tfn f() int {\n\t\treturn 1;\n\t}\n\tviewnml {\n\t\t<text>{f()}</text>\n\t}\n}\n",
        "component Main() {\n\tcomputed a = b;\n\tcomputed b = a;\n\tviewnml {\n\t\t<text>{a}</text>\n\t}\n}\n", "component Main() {\n\tcomputed a = a;\n\tviewnml {\n\t\t<text>\"unused\"</text>\n\t}\n}\n",
        "component Main() {\n\tviewnml {\n\t\t<column><text>\"x\"</column></text>\n\t}\n}\n", "component Main() {\n\tviewnml {\n\t\t<text><button/></text>\n\t}\n}\n",
        "component Main() {\n\tviewnml {\n\t\t<text/>\n\t}\n}\ncomponent Main() {\n\tviewnml {\n\t\t<text/>\n\t}\n}\n",
    ] {
        assert!(compiler::compile_with_registry(&[src], false, &[], &r).is_err(), "accepted {src}");
    }
}

/// Checks string-size limits and the binary patch batch header, component ID and UTF-8 payload.
#[test]
fn strings_and_wire_batch() {
    let r = reg();
    assert!(Value::text(&"a".repeat(MAX_TEXT + 1)).is_err());
    let mut v = vm(SRC, &r);
    v.mount().unwrap();
    let batch = v.take_patches();
    let wire = ui::encode_batch(&batch);
    assert_eq!(&wire[..8], &1u64.to_le_bytes());
    assert_eq!(&wire[8..10], &(batch.patches.len() as u16).to_le_bytes());
    assert_eq!(wire[10], 1);
    assert_eq!(
        &wire[13..29],
        &nexa::contracts::component_id("column").bytes()
    );
    assert!(wire
        .windows("Increase ↑".len())
        .any(|x| x == "Increase ↑".as_bytes()));
}

/// Handler execution and reactive rendering use separate instruction quanta.
#[test]
fn render_uses_fresh_instruction_quantum() {
    let r = reg();
    let m = module("component Main() {\n\tstate int n = 0;\n\tfn inc() {\n\t\tn++;\n\t}\n\tviewnml {\n\t\t<button text={\"x\"} disabled={n >= 1} on:click={inc}/>\n\t}\n}\n", &r);
    let b = binary::encode(&m).unwrap();
    let mut v = Vm::new_with_capabilities(
        Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits {
            fuel: 7,
            ..Limits::default()
        },
        nexa::vm::HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    v.mount().unwrap();
    let mut initial = v.take_patches();
    let disabled = initial
        .patches
        .iter()
        .position(|p| {
            *p == set(
                0,
                nexa::contracts::property_id("button", "disabled").get(),
                Value::Bool(false),
            )
        })
        .unwrap();
    assert_eq!(
        v.dispatch(
            1,
            0,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .unwrap(),
        Execution::Completed(None)
    );
    assert!(v.take_patches().patches.iter().any(|p| matches!(p, Patch::Set { property, value: Value::Bool(true), .. } if *property == nexa::contracts::property_id("button", "disabled"))));
    v.unmount().unwrap();
    v.take_patches();
    v.mount().unwrap();
    // Root state survives unmount; every other initial patch is unchanged.
    initial.patches[disabled] = set(
        0,
        nexa::contracts::property_id("button", "disabled").get(),
        Value::Bool(true),
    );
    assert_eq!(v.take_patches().patches, initial.patches);
}

/// Checks that mixed literal and reactive Unicode text renders correctly and changes only the
/// dependent property.
#[test]
fn raw_utf8_and_mixed_text_binding() {
    let r = reg();
    let mut v = vm("component Main() {\n\tstate int n = 1;\n\tcomputed twice = n * 2;\n\tfn inc() {\n\t\tn++;\n\t}\n\tviewnml {\n\t\t<column><text>Doubled: {twice} ✓</text><button on:click={inc}>Increase ↑</button></column>\n\t}\n}\n", &r);
    v.mount().unwrap();
    let initial = v.take_patches();
    assert!(initial.patches.contains(&set(
        1,
        nexa::contracts::property_id("text", "text").get(),
        text("Doubled: 2 ✓")
    )));
    v.dispatch(
        1,
        2,
        nexa::contracts::component_event_id("button", "click"),
        &[],
    )
    .unwrap();
    assert_eq!(
        v.take_patches().patches,
        vec![set(
            1,
            nexa::contracts::property_id("text", "text").get(),
            text("Doubled: 4 ✓")
        )]
    );
}

/// A deep valid host tree renders without a fixed UI traversal depth limit.
#[test]
fn deep_host_tree_is_limited_by_fuel_and_memory_not_depth() {
    let depth = 40;
    let source = format!(
        "component Main() {{\n\tviewnml {{\n\t\t{}<text>hello</text>{}\n\t}}\n}}\n",
        "<column>".repeat(depth),
        "</column>".repeat(depth)
    );
    let mut machine = vm(&source, &reg());
    machine.mount().unwrap();
    let patches = machine.take_patches();
    assert_eq!(
        patches
            .patches
            .iter()
            .filter(|p| matches!(p, Patch::Create { .. }))
            .count(),
        depth + 1
    );
}

/// More than sixteen transitive computed dependencies are valid without cycles.
#[test]
fn computed_expansion_uses_cycle_detection_not_fixed_depth() {
    let mut source =
        String::from("component Main() {\n\tstate int origin = 42;\n\tcomputed c0 = origin;\n");
    for i in 1..40 {
        source.push_str(&format!("\tcomputed c{i} = c{};\n", i - 1));
    }
    source.push_str("\tviewnml {\n\t\t<text>{c39}</text>\n\t}\n}\n");
    module(&source, &reg());
    let invalid = "component Main() {\n\tcomputed a = b;\n\tcomputed b = a;\n\tviewnml {\n\t\t<text>{a}</text>\n\t}\n}\n";
    assert!(compiler::compile_with_registry(&[invalid], false, &[], &reg()).is_err());
}

/// Slice helpers are pure reactive expressions and track both source operands.
#[test]
fn reactive_slice_and_spread() {
    let r = reg();
    let mut v = vm(
        r#"component Main() {
	state int[] a = int[]{1, 2, 3};
	state int[] b = int[]{4, 5};
	computed joined = append(a[1:], b[:]...);
	fn change() {
		b = append(b, 6);
	}
	viewnml {
		<column><text>{len(joined)}</text><text>{joined[1]}</text><button on:click={change}/></column>
	}
}
"#,
        &r,
    );
    v.mount().unwrap();
    let initial = v.take_patches();
    assert!(initial.patches.contains(&set(
        1,
        nexa::contracts::property_id("text", "text").get(),
        text("4")
    )));
    assert!(initial.patches.contains(&set(
        2,
        nexa::contracts::property_id("text", "text").get(),
        text("3")
    )));
    assert_eq!(
        v.dispatch(
            initial.generation,
            3,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .unwrap(),
        Execution::Completed(None)
    );
    assert_eq!(
        v.take_patches().patches,
        vec![set(
            1,
            nexa::contracts::property_id("text", "text").get(),
            text("5")
        )]
    );
}

/// The two generated calls spend the same render quantum, not one quantum each.
#[test]
fn reactive_slice_helpers_share_render_budget() {
    let r = reg();
    let source = |view: &str| {
        format!("component Main() {{\n\tstate int[] a = int[]{{1}};\n\tstate int[] b = int[]{{2, 3}};\n\tviewnml {{\n\t\t{view}\n\t}}\n}}\n")
    };
    let one = source("<text>{len(append(a,b...))}</text>");
    let two = source(
        "<column><text>{len(append(a,b...))}</text><text>{len(append(a,b...))}</text></column>",
    );
    let build = |src: &str, fuel| {
        let bytes = binary::encode(&module(src, &r)).unwrap();
        Vm::new_with_capabilities(
            Program::link_with_registry(&bytes, &[], &r).unwrap(),
            Limits {
                fuel,
                ..Limits::default()
            },
            nexa::vm::HostCapabilities {
                ui_enabled: true,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let mut single = build(&one, 70);
    single.mount().unwrap();
    let mut limited = build(&two, 70);
    assert!(limited.mount().is_err());
    assert!(!limited.mounted());
    assert!(limited.take_patches().patches.is_empty());
    let mut sufficient = build(&two, 1000);
    sufficient.mount().unwrap();
    assert!(sufficient.take_patches().patches.contains(&set(
        2,
        nexa::contracts::property_id("text", "text").get(),
        text("3")
    )));
}

/// A forged helper with a valid signature and changed code must not become reactive.
#[test]
fn reactive_slice_helper_body_is_verified() {
    let r = reg();
    let mut m = module("component Main() {\n\tstate int[] a = int[]{1, 2};\n\tviewnml {\n\t\t<text>{len(append(a,a...))}</text>\n\t}\n}\n", &r);
    let helper = m
        .functions
        .iter_mut()
        .find(|f| f.name.starts_with("_nexa_append_spread_"))
        .unwrap();
    assert_eq!(helper.code[16], Op::Add(Type::Int));
    helper.code[16] = Op::Sub(Type::Int);
    assert!(verifier::verify(&m)
        .unwrap_err()
        .contains("unsupported instruction in reactive expression"));
}

#[test]
fn ui_range_obeys_compiler_and_vm_feature_profiles() {
    let r = reg();
    let source = r#"component Main() {
	state int[] nums = int[]{1, 2};
	viewnml {
		<column><for each={nums} as="n" key={n}><text>{n}</text></for></column>
	}
}
"#;
    let disabled = vec!["loop.range".to_owned()];
    assert!(compiler::compile_with_feature_profile(
        &[source],
        false,
        None,
        &[],
        &r,
        Language::Sharp,
        None,
        None,
        &[],
        &[],
        &disabled
    )
    .unwrap_err()
    .contains("feature disabled by compiler profile: loop.range"));
    let mut decoded = module(source, &r);
    decoded.execution.disabled_features = disabled.clone();
    assert!(verifier::verify(&decoded)
        .unwrap_err()
        .contains("feature disabled by compiler profile: loop.range"));
    let mut allowed = vm(source, &r);
    allowed.mount().unwrap();
    let mut restricted = vm(source, &r);
    restricted.disable_features(&disabled).unwrap();
    assert!(restricted
        .mount()
        .unwrap_err()
        .contains("feature disabled by VM profile: loop.range"));
}

#[test]
fn tightening_feature_profile_invalidates_reactive_binding_results() {
    let r = reg();
    let source = r#"component Main() {
	state int n = 1;
	state bool changed = false;
	fn change() {
		changed = true;
	}
	viewnml {
		<column><text>{n}</text><button disabled={changed} on:click={change}/></column>
	}
}
"#;
    let mut v = vm(source, &r);
    v.mount().unwrap();
    let initial = v.take_patches();
    v.disable_features(&["int".into()]).unwrap();
    assert!(v
        .dispatch(
            initial.generation,
            2,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .unwrap_err()
        .contains("feature disabled by VM profile: int"));
    assert!(v.take_patches().patches.is_empty());
}

#[test]
fn dynlib_profile_blocks_rendering_linked_component_templates() {
    let r = reg();
    let source = "export component Card() {\n\tviewnml {\n\t\t<column/>\n\t}\n}\n";
    let library = compiler::compile_named(&[source], true, Some("cards"), &[], &r).unwrap();
    let libs = vec![("cards".to_owned(), binary::encode(&library).unwrap())];
    let source = "@use cards \"cards\"\ncomponent Main() {\n\tviewnml {\n\t\t<column><cards::Card/></column>\n\t}\n}\n";
    let application = compiler::compile_with_registry(&[source], false, &libs, &r).unwrap();
    let bytes = binary::encode(&application).unwrap();
    let build = || {
        Vm::new_with_capabilities(
            Program::link_with_registry(&bytes, &libs, &r).unwrap(),
            Limits::default(),
            nexa::vm::HostCapabilities {
                ui_enabled: true,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let mut allowed = build();
    allowed.mount().unwrap();
    let mut restricted = build();
    restricted.disable_features(&["dynlibs".into()]).unwrap();
    assert!(restricted
        .mount()
        .unwrap_err()
        .contains("feature disabled by VM profile: dynlibs"));
}
