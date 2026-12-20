//! Contract identifiers, generated registry bindings and host authorization regressions.

use nexa::{
    contracts::{self, Registry},
    vm::{Execution, Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};

/// Parses the host fixture and returns its `Registry`; panics on invalid fixture declarations.
fn registry() -> Registry {
    contracts::parse(include_str!("fixtures/host.rows")).unwrap()
}

/// Converts numeric identifier `n` (`u128`) into an `Id`; panics if invalid.
fn id(n: u128) -> Id {
    Id::new(n).unwrap()
}

/// Compiles the host fixture and encodes its bytecode. Returns `(Module, Vec<u8>)`; panics on setup
/// errors.
fn example() -> (Module, Vec<u8>) {
    let m = compiler::compile_with_registry(
        &[include_str!("fixtures/host.nxsh")],
        false,
        &[],
        &registry(),
    )
    .unwrap();
    let b = binary::encode(&m).unwrap();
    (m, b)
}

/// Checks zero, negative and overflowing IDs are rejected and the largest unsigned 128-bit ID
/// encodes as sixteen 255 bytes.
#[test]
fn positive_128_bit_id() {
    assert!(Id::new(0).is_err());
    assert!(Id::parse("-1").is_err());
    assert!(Id::parse("340282366920938463463374607431768211456").is_err());
    assert_eq!(
        Id::parse("340282366920938463463374607431768211455")
            .unwrap()
            .bytes(),
        [255; 16]
    );
}

/// Checks the host-call opcode contains its numeric ID, round-trips unchanged, and rejects a binary
/// whose host ID is overwritten with zero.
#[test]
fn numeric_binary_calls() {
    let (m, b) = example();
    let f = m.functions.iter().find(|f| f.name == "Evaluate").unwrap();
    let n = nexa::contracts::function_id("demo", "Double");
    assert!(f.code.contains(&Op::CallHost(n)));
    let needle = n.bytes();
    assert!(b.windows(needle.len()).any(|x| x == needle.as_slice()));
    assert_eq!(binary::decode(&b).unwrap(), m);
    let mut bad = b.clone();
    let pos = b
        .windows(needle.len())
        .position(|x| x == needle.as_slice())
        .unwrap();
    bad[pos..pos + 16].fill(0);
    assert!(binary::decode(&bad).is_err());
}

/// Exercises suspended host requests, invalid sequence and value responses, successive
/// notifications, successful commit and rejection without state loss.
#[test]
fn host_suspend_resume_and_reject() {
    let (m, b) = example();
    let main = m
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    let mut v = Vm::new(
        Program::link_with_registry(&b, &[], &registry()).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let Execution::AwaitingHost(a) = v.start(main, &[]).unwrap() else {
        panic!("expected request")
    };
    assert_eq!(a.function, nexa::contracts::function_id("demo", "Double"));
    assert_eq!(a.args, vec![Value::Int(20)]);
    assert!(v.start(main, &[]).is_err());
    assert!(v.resume(a.sequence + 1, Some(Value::Int(40))).is_err());
    assert!(v.resume(a.sequence, Some(Value::Bool(true))).is_err());
    let Execution::AwaitingHost(c) = v.resume(a.sequence, Some(Value::Int(40))).unwrap() else {
        panic!("expected notify")
    };
    assert_ne!(a.sequence, c.sequence);
    assert_eq!(c.args, vec![Value::Int(40)]);
    assert!(v.resume(a.sequence, None).is_err());
    assert_eq!(
        v.resume(c.sequence, None).unwrap(),
        Execution::Completed(Some(Value::Int(42)))
    );
    assert_eq!(v.invoke("Read", &[]).unwrap(), Some(Value::Int(40)));
    let Execution::AwaitingHost(d) = v.start(main, &[]).unwrap() else {
        panic!()
    };
    v.reject(d.sequence).unwrap();
    assert_eq!(v.invoke("Read", &[]).unwrap(), Some(Value::Int(40)));
    assert!(v.resume(d.sequence, None).is_err());
}

/// Checks that a host response starts a new instruction quantum and the task can finish.
#[test]
fn host_response_renews_instruction_quantum() {
    let (m, b) = example();
    let main = m
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    let mut v = Vm::new(
        Program::link_with_registry(&b, &[], &registry()).unwrap(),
        Limits {
            fuel: 4,
            ..Limits::default()
        },
    )
    .unwrap();
    let Execution::AwaitingHost(a) = v.start(main, &[]).unwrap() else {
        panic!()
    };
    let mut next = v.resume(a.sequence, Some(Value::Int(40))).unwrap();
    for _ in 0..16 {
        if next != Execution::Paused {
            break;
        }
        next = v.resume_execution().unwrap();
    }
    let Execution::AwaitingHost(notify) = next else {
        panic!("expected notification")
    };
    assert_eq!(notify.args, vec![Value::Int(40)]);
    let mut next = v.resume(notify.sequence, None).unwrap();
    for _ in 0..16 {
        if next != Execution::Paused {
            break;
        }
        next = v.resume_execution().unwrap();
    }
    assert_eq!(next, Execution::Completed(Some(Value::Int(42))));
    assert_eq!(v.invoke("Read", &[]).unwrap(), Some(Value::Int(40)));
}

/// Rejects missing registries, incompatible host signatures, forged host IDs, wrong argument types
/// and unauthorized library host calls.
#[test]
fn registry_required_and_forged_signature_denied() {
    let (mut m, b) = example();
    assert!(Program::link(&b, &[]).is_err());
    let wrong = contracts::parse("function 12345678901234567890123456789011 demo Double bool int\nfunction 12345678901234567890123456789012 demo Notify int -").unwrap();
    assert!(Program::link_with_registry(&b, &[], &wrong).is_err());
    m.hosts[0].id = id(999);
    assert!(verifier::verify(&m).is_err());
    assert!(compiler::compile_with_registry(
        &["@use demo \"demo\"\nexport fn Evaluate() int {\n\treturn demo::Double(true);\n}\n"],
        false,
        &[],
        &registry()
    )
    .is_err());
    // A library compiles without a grant; the host decides when the program is linked.
    assert!(compiler::compile_named(
        &["@use demo \"demo\"\nexport fn Bad() int {\n\treturn demo::Double(2);\n}\n"],
        true,
        Some("bad"),
        &[],
        &registry()
    )
    .is_ok());
}

/// Checks component property, event and slot validation, generated TypeScript identifiers and
/// corresponding VM validation APIs.
#[test]
fn component_registry_and_generated_types() {
    let r = registry();
    let c = nexa::contracts::component_id("button");
    assert!(r
        .check_property(
            c,
            nexa::contracts::property_id("button", "disabled"),
            Value::Bool(true)
        )
        .is_ok());
    assert!(r
        .check_property(
            c,
            nexa::contracts::property_id("button", "disabled"),
            Value::Int(1)
        )
        .is_err());
    assert!(r
        .check_event(
            c,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_ok());
    assert!(r
        .check_event(
            c,
            nexa::contracts::component_event_id("button", "click"),
            &[Value::Int(1)]
        )
        .is_err());
    assert!(r
        .check_slot(c, nexa::contracts::slot_id("button", "content"))
        .is_ok());
    assert!(r
        .check_slot(c, nexa::contracts::component_event_id("button", "click"))
        .is_err());
    let (_, b) = example();
    let vm = Vm::new(
        Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert!(vm.component_contract(c).is_some());
    assert!(vm
        .validate_property(
            c,
            nexa::contracts::property_id("button", "disabled"),
            Value::Bool(false)
        )
        .is_ok());
    assert!(vm
        .validate_event(
            c,
            nexa::contracts::component_event_id("button", "click"),
            &[]
        )
        .is_ok());
    assert!(vm
        .validate_slot(c, nexa::contracts::slot_id("button", "content"))
        .is_ok());
}

/// Rejects invalid IDs, duplicate declarations, orphaned members and unsupported contract types.
#[test]
fn duplicate_or_invalid_contract_rejected() {
    for s in [
        "function 0 a b - -",
        "function 1 a b - -\ncomponent 1 c",
        "component 1 c\nproperty 1 2 p bool\nevent 1 2 e -",
        "component 1 c\nproperty 1 2 p int\nproperty 1 3 p bool",
        "property 1 2 p bool",
        "function 1 a b float -",
    ] {
        assert!(contracts::parse(s).is_err(), "accepted {s}");
    }
}

/// Checks that local and imported calls use the corresponding numeric identifiers and execute to
/// the expected integer result.
#[test]
fn local_and_import_calls_have_ids() {
    let l = binary::encode(
        &compiler::compile_named(
            &["export fn Add(int n) int {\n\treturn n + 1;\n}\n"],
            true,
            Some("m"),
            &[],
            &Registry::default(),
        )
        .unwrap(),
    )
    .unwrap();
    let libs = vec![("m".into(), l)];
    let a = compiler::compile(&["@use m \"m\"\nexport fn Evaluate() int {\n\treturn Add(m::Add(40));\n}\nfn Add(int n) int {\n\treturn n + 1;\n}\n"], false, &libs).unwrap();
    let f = a.functions.iter().find(|f| f.name == "Evaluate").unwrap();
    assert!(f.code.contains(&Op::Call(
        a.functions.iter().find(|f| f.name == "Add").unwrap().id
    )));
    assert!(f.code.contains(&Op::CallImport(a.imports[0].id)));
    let mut v = Vm::new(
        Program::link(&binary::encode(&a).unwrap(), &libs).unwrap(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(v.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

/// Verifies that embedded definitions can be merged without inheriting their grants.
/// Panics if definitions disappear, permissions leak or conflicting input is accepted.
#[test]
fn embedded_definition_merge_preserves_explicit_policy() {
    let definitions = contracts::parse(
        "function 81001 fixture Echo int int\ncomponent 81002 fixtureRoot\nproperty 81002 81003 text string\nlibrary-host fixture/lib 81001\n"
    ).unwrap();
    let host = Registry::default();
    let merged = host.with_definitions(&definitions).unwrap();
    assert!(merged.function(id(81001)).is_some());
    assert!(merged.component(id(81002)).is_some());
    assert!(!merged.library_host_allowed("fixture/lib", id(81001)));
    assert!(host.function(id(81001)).is_none());
    let explicit = contracts::parse_with_base(
        "function 81001 fixture Echo int int\nlibrary-host fixture/lib 81001\n",
        &merged,
    )
    .unwrap();
    assert!(explicit.library_host_allowed("fixture/lib", id(81001)));
    assert!(explicit
        .with_definitions(&definitions)
        .unwrap()
        .library_host_allowed("fixture/lib", id(81001)));
    assert!(contracts::parse_with_base("function 81001 fixture Echo bool int\n", &merged).is_err());
    assert!(contracts::parse_with_base("function 81004 fixture Echo int int\n", &merged).is_err());
    assert!(contracts::parse_with_base("component 81002 fixtureRoot\n", &merged).is_err());
    assert!(contracts::parse_with_base(
        "function 81001 fixture Echo int int\nfunction 81001 fixture Echo int int\n",
        &merged
    )
    .is_err());
    assert!(contracts::parse_with_base("library-host fixture/lib 81009\n", &merged).is_err());
}

/// Trusted contract text and the registry no longer have arbitrary aggregate ceilings.
#[test]
fn trusted_contracts_above_old_capacity() {
    let mut text = String::new();
    for i in 1..=1025 {
        text.push_str(&format!("function {i} demo f{i} - -\n"));
    }
    text.push('#');
    text.push_str(&"x".repeat(8 * 1024 * 1024));
    let mut r = contracts::parse(&text).unwrap();
    assert_eq!(r.functions().count(), 1025);
    for i in 1..=1025 {
        r.grant_library_host(&format!("lib/m{i}"), id(1)).unwrap();
    }
    assert!(r.library_host_allowed("lib/m1025", id(1)));
    assert!(r.grant_library_host("lib/m1025", id(1)).is_err());
}

#[test]
fn nsi_contract_identity_includes_version_signature_and_mode() {
    let r = contracts::parse(concat!(
        "nsi-function 0x0001 0x0002 Connect 1.0 sync string int\n",
        "nsi-function 1 2 Connect 2.0 sync string,bool int\n",
        "nsi-function 1 2 Connect 1.0 async string int\n",
        "nsi-function 1 2 Connect 1.0 sync int int\n",
        "nsi-function 1 2 Connect 1.0 sync string bool\n",
        "nsi-event 1 2 DataReceived 1.0 int,string\n",
        "host-event 81005 demo Changed int,string\n",
    ))
    .unwrap();
    let mut f = NsiFunction {
        symbol: NsiSymbol {
            manufacturer: id(1),
            namespace: id(2),
            name: "Connect".into(),
            version: SymbolVersion::INITIAL,
        },
        signature: Signature {
            args: vec![Type::String],
            result: Some(Type::Int),
        },
        asynchronous: false,
    };
    assert_eq!(r.nsi_functions().count(), 5);
    assert_eq!(r.nsi_function(&f), Some(&f));
    f.asynchronous = true;
    assert_eq!(r.nsi_function(&f), Some(&f));
    f.symbol.version = SymbolVersion { major: 2, minor: 0 };
    assert!(r.nsi_function(&f).is_none());
    f.asynchronous = false;
    f.signature.args.push(Type::Bool);
    assert_eq!(r.nsi_function(&f), Some(&f));
    f.symbol.namespace = id(3);
    assert!(r.nsi_function(&f).is_none());
    let mut e = NsiEvent {
        symbol: NsiSymbol {
            manufacturer: id(1),
            namespace: id(2),
            name: "DataReceived".into(),
            version: SymbolVersion::INITIAL,
        },
        args: vec![Type::Int, Type::String],
    };
    assert_eq!(r.nsi_event(&e), Some(&e));
    e.args.reverse();
    assert!(r.nsi_event(&e).is_none());
    assert_eq!(
        r.host_event(id(81005)),
        r.named_host_event("demo", "Changed")
    );
    assert!(r.host_event(id(81005)).is_some());
    let merged = embedded::effective_registry(&r).unwrap();
    assert_eq!(merged.nsi_functions().count(), 5);
    assert_eq!(merged.nsi_events().count(), 1);
    assert_eq!(merged.host_events().count(), 1);
    let merged = Registry::default()
        .with_definitions(&r)
        .unwrap()
        .with_definitions(&r)
        .unwrap();
    assert_eq!(merged.nsi_functions().count(), 5);
    assert_eq!(merged.nsi_events().count(), 1);
    assert_eq!(merged.host_events().count(), 1);
}

#[test]
fn nsi_contract_duplicate_and_invalid_declarations_rejected() {
    for input in [
        "nsi-function 1 2 Connect 1.0 sync string int\nnsi-function 0x1 0x2 Connect 01.0 sync string int",
        "nsi-event 1 2 Data 1.0 int\nnsi-event 1 2 Data 1.0 int",
        "nsi-function 0 2 Connect 1.0 sync - -",
        "nsi-function 1 2 Connect 1.0 invalid - -",
        "nsi-function 1 2 Connect 1.0.0 sync - -",
        "nsi-function 1 2 bad-name 1.0 sync - -",
        "nsi-function 1 2 Connect 1.0 sync invalid -",
        "nsi-event 1 0 Data 1.0 int",
        "host-event 81005 demo Changed int\nfunction 81005 demo Run - -",
        "function 81005 demo Run - -\nhost-event 81005 demo Changed int",
        "host-event 81005 demo Changed int\ncomponent 81005 Panel",
        "host-event 81005 demo Changed int\nhost-event 81006 demo Changed bool",
    ] {
        assert!(contracts::parse(input).is_err(), "accepted {input}");
    }
    let base = contracts::parse("host-event 81005 demo Changed int").unwrap();
    assert!(contracts::parse_with_base("host-event 81005 demo Changed int", &base).is_ok());
    assert!(contracts::parse_with_base("host-event 81005 demo Changed bool", &base).is_err());
    let conflicting = contracts::parse("host-event 81005 demo Changed bool").unwrap();
    assert!(base.with_definitions(&conflicting).is_err());
    assert_eq!(base.host_event(id(81005)).unwrap().args, vec![Type::Int]);
}

#[test]
fn nsi_contract_registration_validates_direct_api_before_mutation() {
    use std::sync::Arc;
    let mut r = Registry::default();
    let mut f = NsiFunction {
        symbol: NsiSymbol {
            manufacturer: id(1),
            namespace: id(2),
            name: "Run".into(),
            version: SymbolVersion::INITIAL,
        },
        signature: Signature {
            args: vec![Type::Reference(ReferenceType::Callable {
                asynchronous: false,
                signature: Arc::new(Signature {
                    args: vec![],
                    result: None,
                }),
            })],
            result: None,
        },
        asynchronous: false,
    };
    assert!(r.register_nsi_function(f.clone()).is_err());
    assert_eq!(r.nsi_functions().count(), 0);
    f.signature.args.clear();
    r.register_nsi_function(f.clone()).unwrap();
    assert!(r.register_nsi_function(f).is_err());
    assert_eq!(r.nsi_functions().count(), 1);
}

/// A program declares its host needs itself, with components spanning several lines, and links
/// against a registry offered by name only.
#[test]
fn source_declarations_bind_to_the_host_by_name() {
    let source = "#registry
	component button(string text, bool disabled) {
		event click();
		slot content;
	}
	function demo::Double(int) -> int
#end

@use demo \"demo\"

export async fn Evaluate() int {
	return await demo::Double(21);
}

component Main() {
	viewnml {
		<button text={\"go\"}></button>
	}
}
";
    let formatted = nexa_compiler::compiler::formatter::format(source).unwrap();
    assert_eq!(formatted, source);
    let m = compiler::compile(&[source], false, &[]).unwrap();
    let app = binary::encode(&m).unwrap();
    let required = linker::Program::requirements(&app, &[]).unwrap();
    let offer = required.offer(&["demo::Double"], &["button"], &[]).unwrap();
    linker::Program::link_with_registry(&app, &[], &offer).unwrap();
    assert!(linker::Program::link(&app, &[]).is_err());
}
