//! Trusted text and UI capabilities through the existing typed host protocol.
use nexa::{
    vm::{Execution, HostCapabilities, Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};

fn make(host: HostCapabilities) -> Vm {
    let r = contracts::parse(include_str!("fixtures/logic.rows")).unwrap();
    let m =
        compiler::compile_with_registry(&[include_str!("fixtures/text-host.nxsh")], false, &[], &r)
            .unwrap();
    let b = binary::encode(&m).unwrap();
    Vm::new_with_capabilities(
        Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
        host,
    )
    .unwrap()
}

#[test]
fn text_contract_and_default_ui_denial() {
    let mut vm = make(HostCapabilities::default());
    assert_eq!(vm.mount().unwrap_err(), "UI host required");
    assert!(vm.take_patches().patches.is_empty());
    let Execution::AwaitingHost(print) = vm.start(Id::symbol("function", "Echo"), &[]).unwrap()
    else {
        panic!("expected print")
    };
    assert_eq!(print.function.get(), text_host::PRINT);
    assert_eq!(print.args, vec![Value::text("Name: ").unwrap()]);
    let Execution::AwaitingHost(read) = vm.resume(print.sequence, None).unwrap() else {
        panic!("expected read")
    };
    assert_eq!(read.function.get(), text_host::READ_LINE);
    let name = Value::text("Ada").unwrap();
    let Execution::AwaitingHost(line) = vm.resume(read.sequence, Some(name.clone())).unwrap()
    else {
        panic!("expected line")
    };
    assert_eq!(line.function.get(), text_host::PRINT_LINE);
    assert_eq!(line.args, vec![name.clone()]);
    assert_eq!(
        vm.resume(line.sequence, None).unwrap(),
        Execution::Completed(Some(name))
    );
}

#[test]
fn text_capabilities_are_independent() {
    let mut vm = make(HostCapabilities {
        text_input_enabled: false,
        ..Default::default()
    });
    assert!(vm
        .start(Id::symbol("function", "Read"), &[])
        .unwrap_err()
        .contains("text input disabled"));
    assert!(vm
        .start(Id::symbol("function", "ReadChar"), &[])
        .unwrap_err()
        .contains("text input disabled"));
    assert!(vm
        .start(Id::symbol("function", "ReadKey"), &[])
        .unwrap_err()
        .contains("text input disabled"));
    assert!(matches!(
        vm.start(Id::symbol("function", "Write"), &[]).unwrap(),
        Execution::AwaitingHost(_)
    ));
    let mut vm = make(HostCapabilities {
        text_output_enabled: false,
        ui_enabled: true,
        ..Default::default()
    });
    assert!(vm
        .start(Id::symbol("function", "Write"), &[])
        .unwrap_err()
        .contains("text output disabled"));
    vm.mount().unwrap();
    assert!(!vm.take_patches().patches.is_empty());
    assert!(matches!(
        vm.start(Id::symbol("function", "Read"), &[]).unwrap(),
        Execution::AwaitingHost(_)
    ));
}

#[test]
fn read_char_uses_typed_text_host() {
    let mut vm = make(HostCapabilities::default());
    let Execution::AwaitingHost(read) = vm.start(Id::symbol("function", "ReadChar"), &[]).unwrap()
    else {
        panic!("expected read char")
    };
    assert_eq!(read.function.get(), text_host::READ_CHAR);
    assert!(read.args.is_empty());
    let value = Value::text("😀").unwrap();
    assert_eq!(
        vm.resume(read.sequence, Some(value.clone())).unwrap(),
        Execution::Completed(Some(value))
    );
}

#[test]
fn read_key_uses_distinct_typed_text_host() {
    let mut vm = make(HostCapabilities::default());
    let Execution::AwaitingHost(read) = vm.start(Id::symbol("function", "ReadKey"), &[]).unwrap()
    else {
        panic!("expected read key")
    };
    assert_eq!(read.function.get(), text_host::READ_KEY);
    assert!(read.args.is_empty());
    let value = Value::text("ä").unwrap();
    assert_eq!(
        vm.resume(read.sequence, Some(value.clone())).unwrap(),
        Execution::Completed(Some(value))
    );
}

#[test]
fn shared_fuel_is_not_replenished_by_host_response() {
    let mut vm = make(HostCapabilities::default());
    let id = Id::symbol("function", "ReadChar");
    vm.set_shared_fuel_budget(Some(100));
    let Execution::AwaitingHost(read) = vm.start(id, &[]).unwrap() else {
        panic!("expected read char")
    };
    let after_request = vm.shared_fuel_remaining().unwrap();
    assert!(after_request < 100);
    let value = Value::text("a").unwrap();
    assert_eq!(
        vm.resume(read.sequence, Some(value.clone())).unwrap(),
        Execution::Completed(Some(value))
    );
    assert!(vm.shared_fuel_remaining().unwrap() < after_request);
    let Execution::AwaitingHost(read) = vm.start(id, &[]).unwrap() else {
        panic!("expected read char")
    };
    let before_rejection = vm.shared_fuel_remaining();
    vm.reject(read.sequence).unwrap();
    assert_eq!(vm.shared_fuel_remaining(), before_rejection);
}

/// An oversized incoming response cannot take ownership of an accepted pending call.
#[test]
fn shared_memory_rejects_host_response_before_consuming_continuation() {
    let mut vm = make(HostCapabilities::default());
    let Execution::AwaitingHost(read) = vm.start(Id::symbol("function", "ReadChar"), &[]).unwrap()
    else {
        panic!("expected read char")
    };
    let retained = vm.shared_memory_used().unwrap();
    vm.set_shared_memory_budget(Some(retained)).unwrap();
    assert!(vm
        .resume(read.sequence, Some(Value::text("a").unwrap()))
        .unwrap_err()
        .contains("shared logical memory budget exceeded"));
    assert_eq!(vm.pending_requests(), vec![read.sequence]);
    assert_eq!(vm.shared_memory_used().unwrap(), retained);
    vm.set_shared_memory_budget(None).unwrap();
    let value = Value::text("a").unwrap();
    assert_eq!(
        vm.resume(read.sequence, Some(value.clone())).unwrap(),
        Execution::Completed(Some(value))
    );
}

#[test]
fn scalar_host_responses_are_validated_before_consuming_request() {
    for name in ["ReadChar", "ReadKey"] {
        let mut vm = make(HostCapabilities::default());
        for valid in ["w", "ä", "😀", "\n"] {
            let Execution::AwaitingHost(read) =
                vm.start(Id::symbol("function", name), &[]).unwrap()
            else {
                panic!("expected text input")
            };
            for invalid in ["", "abc", "a\u{0308}"] {
                assert_eq!(
                    vm.resume(read.sequence, Some(Value::text(invalid).unwrap()))
                        .unwrap_err(),
                    "expected one Unicode character"
                );
                assert_eq!(vm.pending_requests(), vec![read.sequence]);
            }
            let value = Value::text(valid).unwrap();
            assert_eq!(
                vm.resume(read.sequence, Some(value.clone())).unwrap(),
                Execution::Completed(Some(value))
            );
        }
    }
}

#[test]
fn line_input_retains_empty_and_multi_scalar_responses() {
    let mut vm = make(HostCapabilities::default());
    for text in ["", "abc"] {
        let Execution::AwaitingHost(read) = vm.start(Id::symbol("function", "Read"), &[]).unwrap()
        else {
            panic!("expected line input")
        };
        let value = Value::text(text).unwrap();
        assert_eq!(
            vm.resume(read.sequence, Some(value.clone())).unwrap(),
            Execution::Completed(Some(value))
        );
    }
}

#[test]
fn native_host_overrides_replace_existing_handlers_after_creation() {
    let registry = contracts::parse(text_host::CONTRACT).unwrap();
    let read = registry
        .function(Id::new(text_host::READ_LINE).unwrap())
        .unwrap();
    let id = Id::symbol("function", "Read");
    let mut vm = make(HostCapabilities::default());
    let Execution::AwaitingHost(request) = vm.start(id, &[]).unwrap() else {
        panic!("expected read")
    };
    assert_eq!(vm.dispatch_host_override(&request).unwrap(), None);
    vm.register_host_override(read, |_| Ok(Some(Value::text("first")?)))
        .unwrap();
    vm.register_host_override(read, |_| Ok(Some(Value::text("second")?)))
        .unwrap();
    assert_eq!(
        vm.dispatch_host_override(&request).unwrap(),
        Some(Execution::Completed(Some(Value::text("second").unwrap())))
    );
    assert!(vm.dispatch_host_override(&request).is_err());
    let mut invalid = read.clone();
    invalid.signature.result = Some(Type::Int);
    assert!(vm
        .register_host_override(&invalid, |_| Ok(Some(Value::Int(1))))
        .is_err());
    vm.register_host_override(read, |_| Ok(Some(Value::Int(1))))
        .unwrap();
    let Execution::AwaitingHost(request) = vm.start(id, &[]).unwrap() else {
        panic!("expected read")
    };
    assert!(vm
        .dispatch_host_override(&request)
        .unwrap_err()
        .contains("type mismatch"));
    assert!(vm.pending_requests().is_empty());
    let mut disabled = make(HostCapabilities {
        text_input_enabled: false,
        ..Default::default()
    });
    disabled
        .register_host_override(read, |_| panic!("disabled input must not run"))
        .unwrap();
    assert!(disabled
        .start(id, &[])
        .unwrap_err()
        .contains("text input disabled"));
}
