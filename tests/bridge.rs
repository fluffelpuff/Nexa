#![cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
use nexa::{
    bridge::{
        CallbackProgress, Configuration, Contract, Event, Frame, Message, Session, WireAggregate,
        WireValue, MAX_PAYLOAD,
    },
    Id, ReferenceType, Signature, Type, Value,
};
use std::io::Cursor;

fn id(n: u128) -> Id {
    Id::new(n).unwrap()
}
fn config() -> Configuration {
    Configuration {
        functions: vec![Contract {
            id: id(1),
            name: "Calculate".into(),
            asynchronous: false,
            signature: Signature {
                args: vec![Type::Int],
                result: Some(Type::Int),
            },
        }],
        callbacks: vec![Contract {
            id: id(2),
            name: "Print".into(),
            asynchronous: false,
            signature: Signature {
                args: vec![Type::String],
                result: None,
            },
        }],
    }
}
fn ready(config: Configuration) -> Session {
    let mut s = Session::new(config.clone()).unwrap();
    let hello = s.hello().unwrap();
    assert_eq!(hello.encode().unwrap(), b"\x01\x0b\x05\x0b\x00NBP\x01\x00");
    assert_eq!(
        s.receive(hello).unwrap(),
        Event::SendConfig(Frame {
            id: 0,
            message: Message::Config(config)
        })
    );
    s
}
fn frame(id: usize, message: Message) -> Frame {
    Frame { id, message }
}
fn text(s: &str) -> Value {
    Value::text(s).unwrap()
}

#[test]
fn wire_roundtrip_and_stream_boundaries() {
    let tuple = Value::make(
        Type::Tuple(vec![Type::Int, Type::String].into()),
        vec![Value::Int(-42), text("Grüße")],
    )
    .unwrap();
    let frames = vec![
        frame(0, Message::Hello),
        frame(0, Message::Config(config())),
        frame(
            257,
            Message::Call {
                function: id(1),
                args: vec![tuple, Value::float(1.25).unwrap()],
            },
        ),
        frame(257, Message::Return(Some(Value::Int(42)))),
        frame(
            2,
            Message::Callback {
                parent: 257,
                function: id(2),
                args: vec![text("ok")],
            },
        ),
        frame(2, Message::CallbackReturn(None)),
        frame(257, Message::Error("failed".into())),
        frame(257, Message::Cancel),
        frame(0, Message::Release(10)),
        frame(0, Message::Close),
    ];
    let mut stream = Vec::new();
    for f in &frames {
        let bytes = f.encode().unwrap();
        assert_eq!(Frame::decode(&bytes).unwrap(), *f);
        assert!(Frame::decode(&bytes[..bytes.len() - 1]).is_err());
        f.write_to(&mut stream).unwrap();
    }
    let mut stream = Cursor::new(stream);
    for f in frames {
        assert_eq!(Frame::read_from(&mut stream).unwrap(), f);
    }
    assert!(Frame::read_from(&mut stream).is_err());
}

#[test]
fn wire_rejects_bad_headers_and_references() {
    let hello = frame(0, Message::Hello).encode().unwrap();
    let mut bad = hello.clone();
    bad[9] = 2;
    assert!(Frame::decode(&bad).is_err());
    let mut bad = hello.clone();
    bad.push(0);
    assert!(Frame::decode(&bad).is_err());
    assert!(Frame::decode(&[10, 0x22, 0, 0, 0x0b, 0]).is_err());
    let mut oversized = vec![10, 0x23];
    oversized.extend_from_slice(&((MAX_PAYLOAD as u32) + 1).to_le_bytes());
    oversized.extend_from_slice(&[0x0b, 0]);
    assert!(Frame::read_from(&mut Cursor::new(oversized)).is_err());
    assert!(frame(
        1,
        Message::Return(Some(Value::NullReference(ReferenceType::TcpConnection)))
    )
    .encode()
    .is_err());
    assert!(frame(2, Message::Return(None)).encode().is_err());
    let mut config = config();
    config.callbacks[0].signature.args = vec![Type::Slice(
        Type::Reference(ReferenceType::TcpConnection).into(),
    )];
    assert!(Session::new(config).is_ok());
}

#[test]
fn contract_and_pending_counts_exceed_former_256_limit() {
    let mut cfg = config();
    for n in 3..303u128 {
        cfg.functions.push(Contract {
            id: id(n),
            name: format!("Function{n}"),
            asynchronous: false,
            signature: Signature {
                args: vec![Type::Int],
                result: None,
            },
        });
    }
    cfg.functions[0].signature.args = vec![Type::Int; 300];
    let config_frame = frame(0, Message::Config(cfg.clone()));
    assert_eq!(
        Frame::decode(&config_frame.encode().unwrap()).unwrap(),
        config_frame
    );
    let mut session = ready(cfg);
    for sequence in 1..=300 {
        session
            .begin_call(sequence, id(3), &[Value::Int(1)])
            .unwrap();
    }
}

#[test]
fn session_checks_callback_contract_and_parent_before_dispatch() {
    let mut s = ready(config());
    assert!(s.begin_call(7, id(1), &[Value::Bool(true)]).is_err());
    let call = s.begin_call(7, id(1), &[Value::Int(20)]).unwrap();
    assert_eq!(call.id, 1);
    assert!(s.begin_call(7, id(1), &[Value::Int(20)]).is_err());
    assert!(s
        .receive(frame(
            2,
            Message::Callback {
                parent: 3,
                function: id(2),
                args: vec![text("bad")]
            }
        ))
        .is_err());
    assert!(s
        .receive(frame(
            2,
            Message::Callback {
                parent: 1,
                function: id(3),
                args: vec![text("bad")]
            }
        ))
        .is_err());
    assert!(s
        .receive(frame(
            2,
            Message::Callback {
                parent: 1,
                function: id(2),
                args: vec![Value::Int(2)]
            }
        ))
        .is_err());
    let callback = frame(
        2,
        Message::Callback {
            parent: 1,
            function: id(2),
            args: vec![text("ok")],
        },
    );
    assert_eq!(
        s.receive(callback.clone()).unwrap(),
        Event::Callback {
            id: 2,
            sequence: 7,
            function: id(2),
            args: vec![text("ok")]
        }
    );
    assert!(s.receive(callback.clone()).is_err());
    assert!(s
        .receive(frame(1, Message::Return(Some(Value::Int(42)))))
        .is_err());
    assert!(s.complete_callback(2, Some(Value::Int(1))).is_err());
    assert_eq!(
        s.complete_callback(2, None).unwrap(),
        frame(2, Message::CallbackReturn(None))
    );
    assert!(s.receive(callback).is_err());
    assert!(s
        .receive(frame(1, Message::Return(Some(Value::Bool(true)))))
        .is_err());
    assert_eq!(
        s.receive(frame(1, Message::Return(Some(Value::Int(42)))))
            .unwrap(),
        Event::Returned {
            sequence: 7,
            value: Some(Value::Int(42))
        }
    );
    assert!(s
        .receive(frame(1, Message::Return(Some(Value::Int(42)))))
        .is_err());
}

#[test]
fn cancellation_and_disconnect_invalidate_calls() {
    let mut s = ready(config());
    let a = s.begin_call(7, id(1), &[Value::Int(1)]).unwrap();
    let b = s.begin_call(8, id(1), &[Value::Int(2)]).unwrap();
    s.receive(frame(
        2,
        Message::Callback {
            parent: a.id,
            function: id(2),
            args: vec![text("ok")],
        },
    ))
    .unwrap();
    assert_eq!(s.prune(&[8]), vec![frame(a.id, Message::Cancel)]);
    assert!(s.complete_callback(2, None).is_err());
    assert!(s
        .receive(frame(a.id, Message::Return(Some(Value::Int(1)))))
        .is_err());
    assert_eq!(
        s.receive(frame(b.id, Message::Error("oops".into())))
            .unwrap(),
        Event::Failed {
            sequence: 8,
            error: "oops".into()
        }
    );
    s.begin_call(9, id(1), &[Value::Int(3)]).unwrap();
    assert_eq!(
        s.receive(frame(0, Message::Close)).unwrap(),
        Event::Closed { sequences: vec![9] }
    );
    assert!(s.begin_call(10, id(1), &[Value::Int(3)]).is_err());
}

#[cfg(unix)]
#[test]
fn unix_transport_is_bidirectional() {
    let (mut host, mut peer) = nexa::bridge::unix_pair().unwrap();
    let hello = frame(0, Message::Hello);
    host.write(&hello).unwrap();
    assert_eq!(Frame::read_from(&mut peer).unwrap(), hello);
    hello.write_to(&mut peer).unwrap();
    assert_eq!(host.read().unwrap(), hello);
}

#[test]
fn vm_host_request_binding_and_typed_resume() {
    use nexa::{
        binary, contracts,
        linker::Program,
        vm::{Execution, Limits, Vm},
    };
    let registry = contracts::parse(include_str!("fixtures/host.rows")).unwrap();
    let module = nexa_compiler::compiler::compile_with_registry(
        &[include_str!("fixtures/host.nxsh")],
        false,
        &[],
        &registry,
    )
    .unwrap();
    let entry = module
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected host request")
    };
    let host = registry.function(request.function).unwrap();
    let mut s = ready(Configuration {
        functions: vec![Contract {
            id: host.id,
            name: host.name.clone(),
            asynchronous: false,
            signature: host.signature.clone(),
        }],
        callbacks: vec![],
    });
    let mut forged = request.clone();
    forged.sequence += 1;
    assert!(s.begin_host_call(&vm, &forged).is_err());
    let call = s.begin_host_call(&vm, &request).unwrap();
    let Event::Returned { sequence, value } = s
        .receive(frame(call.id, Message::Return(Some(Value::Int(40)))))
        .unwrap()
    else {
        panic!("expected return")
    };
    let Execution::AwaitingHost(next) = vm.resume(sequence, value).unwrap() else {
        panic!("expected notify")
    };
    assert!(s.begin_host_call(&vm, &request).is_err());
    assert_eq!(
        vm.resume(next.sequence, None).unwrap(),
        Execution::Completed(Some(Value::Int(42)))
    );
}

#[cfg(windows)]
#[test]
fn windows_named_pipe_pair_is_bidirectional_and_private() {
    let (mut host, mut peer) = nexa::bridge::named_pipe_pair().unwrap();
    let (mut other_host, mut other_peer) = nexa::bridge::named_pipe_pair().unwrap();
    let hello = frame(0, Message::Hello);
    let close = frame(0, Message::Close);
    host.write(&hello).unwrap();
    other_host.write(&close).unwrap();
    assert_eq!(Frame::read_from(&mut peer).unwrap(), hello);
    assert_eq!(Frame::read_from(&mut other_peer).unwrap(), close);
    close.write_to(&mut peer).unwrap();
    hello.write_to(&mut other_peer).unwrap();
    assert_eq!(host.read().unwrap(), close);
    assert_eq!(other_host.read().unwrap(), hello);
    drop(peer);
    assert!(host.read().is_err());
}

#[test]
fn reference_wire_forms_preserve_message_tags_and_reject_invalid_handles() {
    let wire = WireValue::Reference {
        ty: ReferenceType::TcpConnection,
        handle: Some(257),
    };
    let null = WireValue::Reference {
        ty: ReferenceType::TcpConnection,
        handle: None,
    };
    let frames = [
        (
            3,
            frame(
                1,
                Message::CallWithReferences {
                    function: id(1),
                    args: vec![WireValue::Plain(Value::Int(42)), wire.clone()],
                },
            ),
        ),
        (4, frame(1, Message::ReturnReference(wire.clone()))),
        (
            5,
            frame(
                2,
                Message::CallbackWithReferences {
                    parent: 1,
                    function: id(2),
                    args: vec![null.clone()],
                },
            ),
        ),
        (6, frame(2, Message::CallbackReturnReference(null))),
    ];
    for (tag, f) in frames {
        let bytes = f.encode().unwrap();
        assert_eq!(bytes[0], tag);
        assert_eq!(Frame::decode(&bytes).unwrap(), f);
        assert_eq!(Frame::read_from(&mut Cursor::new(bytes)).unwrap(), f);
    }
    let bytes = frame(1, Message::ReturnReference(wire)).encode().unwrap();
    assert_eq!(bytes, vec![4, 0x0b, 6, 0x0b, 1, 1, 0x1a, 1, 0x22, 1, 1]);
    let mut bad = bytes.clone();
    bad[7] = 2;
    assert!(Frame::decode(&bad).is_err());
    assert!(frame(
        1,
        Message::ReturnReference(WireValue::Reference {
            ty: ReferenceType::TcpConnection,
            handle: Some(0)
        })
    )
    .encode()
    .is_err());
    assert!(Frame::decode(&[4, 0x0b, 5, 0x0b, 1, 1, 0x1a, 1, 0x0b, 0]).is_err());
    assert!(
        frame(1, Message::ReturnReference(WireValue::Plain(Value::Int(0))))
            .encode()
            .is_err()
    );
}

#[cfg(not(feature = "without-reference"))]
#[test]
fn reference_transfer_requires_a_live_vm_continuation() {
    use nexa::{
        binary, contracts,
        linker::Program,
        vm::{Execution, Limits, Vm},
    };
    let registry = contracts::parse(include_str!("fixtures/host.rows")).unwrap();
    let module = nexa_compiler::compiler::compile_with_registry(
        &[include_str!("fixtures/host.nxsh")],
        false,
        &[],
        &registry,
    )
    .unwrap();
    let entry = module
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected host request")
    };
    let ty = Type::Reference(ReferenceType::TcpConnection);
    let mut cfg = config();
    cfg.functions[0].signature = Signature {
        args: vec![ty.clone()],
        result: Some(ty),
    };
    let mut s = ready(cfg);
    let null = Value::NullReference(ReferenceType::TcpConnection);
    assert!(s
        .begin_call(request.sequence, id(1), &[null.clone()])
        .is_err());
    assert!(s
        .begin_reference_call(&vm, request.sequence + 1, id(1), &[null.clone()])
        .is_err());
    let call = s
        .begin_reference_call(&vm, request.sequence, id(1), &[null.clone()])
        .unwrap();
    let reply = frame(
        call.id,
        Message::ReturnReference(WireValue::Reference {
            ty: ReferenceType::TcpConnection,
            handle: None,
        }),
    );
    assert!(s.receive(reply.clone()).is_err());
    vm.cancel_task(request.sequence).unwrap();
    assert!(s.receive_with_vm(&vm, reply).is_err());
    assert_eq!(s.prune(&[]), vec![frame(call.id, Message::Cancel)]);
}

#[test]
fn nested_reference_wire_roundtrip_and_validation() {
    let reference = Type::Reference(ReferenceType::TcpConnection);
    let ty = Type::Tuple(
        vec![
            Type::Int,
            Type::Slice(reference.clone().into()),
            Type::Optional(reference.clone().into()),
        ]
        .into(),
    );
    // Tuple(3): int(42), slice(2): handle(257), null, optional: absent.
    let mut body = vec![3, 0];
    body.extend_from_slice(&42i64.to_le_bytes());
    body.extend_from_slice(&[2, 0, 1, 0x22, 1, 1, 0, 0]);
    let aggregate = WireAggregate::new(ty.clone(), body.clone()).unwrap();
    assert_eq!(aggregate.ty(), &ty);
    assert_eq!(aggregate.body(), body.as_slice());
    let wire = WireValue::Aggregate(aggregate);
    for f in [
        frame(
            1,
            Message::CallWithReferences {
                function: id(1),
                args: vec![wire.clone()],
            },
        ),
        frame(1, Message::ReturnReference(wire.clone())),
        frame(
            2,
            Message::CallbackWithReferences {
                parent: 1,
                function: id(2),
                args: vec![wire.clone()],
            },
        ),
        frame(2, Message::CallbackReturnReference(wire)),
    ] {
        let bytes = f.encode().unwrap();
        assert_eq!(Frame::decode(&bytes).unwrap(), f);
        assert_eq!(Frame::read_from(&mut Cursor::new(bytes)).unwrap(), f);
    }
    let mut bad = body.clone();
    bad[12] = 2;
    assert!(WireAggregate::new(ty.clone(), bad).is_err());
    let mut bad = body.clone();
    bad[14] = 0;
    bad[15] = 0;
    assert!(WireAggregate::new(ty.clone(), bad).is_err());
    let mut bad = body.clone();
    bad.push(0);
    assert!(WireAggregate::new(ty.clone(), bad).is_err());
    let mut bad = body;
    bad.pop();
    assert!(WireAggregate::new(ty, bad).is_err());
    assert!(WireAggregate::new(reference.clone(), vec![0]).is_err());
    let slice = Type::Slice(reference.into());
    assert!(WireAggregate::new(slice.clone(), vec![0, 0]).is_ok());
    let value = Value::Sequence(
        slice,
        vec![Value::NullReference(ReferenceType::TcpConnection)].into(),
    );
    let mut ordinary = Vec::new();
    nexa::binary::append_value(&mut ordinary, &value);
    assert!(nexa::binary::read_values(&ordinary).is_err());
    assert!(frame(1, Message::Return(Some(value))).encode().is_err());
}

#[test]
fn nested_reference_map_order_is_checked() {
    let ty = Type::Map(
        Type::Byte.into(),
        Type::Reference(ReferenceType::TcpConnection).into(),
    );
    assert!(WireAggregate::new(ty.clone(), vec![2, 0, 1, 0, 2, 0]).is_ok());
    assert!(WireAggregate::new(ty.clone(), vec![2, 0, 2, 0, 1, 0]).is_err());
    assert!(WireAggregate::new(ty, vec![2, 0, 1, 0, 1, 0]).is_err());
}

#[cfg(not(feature = "without-reference"))]
#[test]
fn nested_reference_session_preserves_continuation_and_callback_contract() {
    use nexa::{
        binary, contracts,
        linker::Program,
        vm::{Execution, Limits, Vm},
    };
    let registry = contracts::parse(include_str!("fixtures/host.rows")).unwrap();
    let module = nexa_compiler::compiler::compile_with_registry(
        &[include_str!("fixtures/host.nxsh")],
        false,
        &[],
        &registry,
    )
    .unwrap();
    let entry = module
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected host request")
    };
    let ty = Type::Slice(Type::Reference(ReferenceType::TcpConnection).into());
    let value = Value::Sequence(
        ty.clone(),
        vec![Value::NullReference(ReferenceType::TcpConnection)].into(),
    );
    let mut cfg = config();
    let sig = Signature {
        args: vec![ty.clone()],
        result: Some(ty),
    };
    cfg.functions[0].signature = sig.clone();
    cfg.callbacks[0].signature = sig;
    let mut s = ready(cfg);
    assert!(s
        .begin_call(request.sequence, id(1), &[value.clone()])
        .is_err());
    let call = s
        .begin_reference_call(&vm, request.sequence, id(1), &[value.clone()])
        .unwrap();
    let Message::CallWithReferences { args, .. } = call.message else {
        panic!("expected nested reference call")
    };
    let callback = frame(
        2,
        Message::CallbackWithReferences {
            parent: call.id,
            function: id(2),
            args: args.clone(),
        },
    );
    assert!(s.receive(callback.clone()).is_err());
    assert_eq!(
        s.receive_with_vm(&vm, callback).unwrap(),
        Event::Callback {
            id: 2,
            sequence: request.sequence,
            function: id(2),
            args: vec![value.clone()]
        }
    );
    assert!(s.complete_callback(2, Some(value.clone())).is_err());
    let response = s
        .complete_callback_with_vm(&vm, 2, Some(value.clone()))
        .unwrap();
    let Message::CallbackReturnReference(wire) = response.message else {
        panic!("expected nested reference result")
    };
    let reply = frame(call.id, Message::ReturnReference(wire));
    assert!(s.receive(reply.clone()).is_err());
    vm.cancel_task(request.sequence).unwrap();
    assert!(s.receive_with_vm(&vm, reply).is_err());
    assert_eq!(s.prune(&[]), vec![frame(call.id, Message::Cancel)]);
}

// Private callbacks use the original module, transaction and remaining fuel.
fn callback_vm() -> (nexa::vm::Vm, Id, Configuration) {
    use nexa::{
        binary, contracts,
        linker::Program,
        vm::{Limits, Vm},
    };
    let registry = contracts::parse(include_str!("fixtures/host.rows")).unwrap();
    let source = format!(
        "{}\n{}",
        include_str!("fixtures/host.nxsh"),
        r#"
fn BridgeIncrement(int delta) int {
    count = count + delta;
    return count;
}
fn BridgeCallback(int delta) int {
    return BridgeIncrement(delta);
}
fn BridgeExternal(int delta) int {
    count = count + delta;
    return demo::Double(count);
}
"#
    );
    let module = nexa_compiler::compiler::compile_with_registry(
        &[nexa_compiler::compiler::formatter::format(&source)
            .unwrap()
            .as_str()],
        false,
        &[],
        &registry,
    )
    .unwrap();
    let entry = module
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    let host = registry
        .function(nexa::contracts::function_id("demo", "Double"))
        .unwrap();
    let callbacks = ["BridgeCallback", "BridgeExternal"]
        .into_iter()
        .map(|name| {
            let f = module.functions.iter().find(|f| f.name == name).unwrap();
            assert!(!f.exported);
            Contract {
                id: f.id,
                name: f.name.clone(),
                asynchronous: f.asynchronous,
                signature: f.signature.clone(),
            }
        })
        .collect();
    let config = Configuration {
        functions: vec![Contract {
            id: host.id,
            name: host.name.clone(),
            asynchronous: false,
            signature: host.signature.clone(),
        }],
        callbacks,
    };
    let bytes = binary::encode(&module).unwrap();
    let vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    (vm, entry, config)
}

#[test]
fn vm_callback_returns_to_same_pending_turn_and_preserves_rollback() {
    use nexa::vm::Execution;
    let (mut vm, entry, config) = callback_vm();
    let function = config.callbacks[0].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected host request")
    };
    let call = session.begin_host_call(&vm, &request).unwrap();
    vm.set_shared_fuel_budget(Some(100));
    for (id, delta, expected) in [(2, 2, 22), (4, 3, 25)] {
        let reply = session
            .dispatch_callback(
                &mut vm,
                frame(
                    id,
                    Message::Callback {
                        parent: call.id,
                        function,
                        args: vec![Value::Int(delta)],
                    },
                ),
            )
            .unwrap();
        assert_eq!(
            reply,
            frame(id, Message::CallbackReturn(Some(Value::Int(expected))))
        );
        assert_eq!(vm.pending_requests(), vec![request.sequence]);
    }
    assert!(vm.shared_fuel_remaining().unwrap() < 100);
    vm.reject(request.sequence).unwrap();
    assert_eq!(
        session.prune(&vm.pending_requests()),
        vec![frame(call.id, Message::Cancel)]
    );
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
}

#[test]
fn vm_callback_contract_mismatch_does_not_consume_original_request() {
    use nexa::vm::Execution;
    let (mut vm, entry, mut config) = callback_vm();
    let function = config.callbacks[0].id;
    config.callbacks[0].name = "WrongName".into();
    let mut session = ready(config);
    let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected host request")
    };
    let call = session.begin_host_call(&vm, &request).unwrap();
    let reply = session
        .dispatch_callback(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(2)],
                },
            ),
        )
        .unwrap();
    assert!(matches!(reply.message, Message::Error(_)));
    assert_eq!(vm.pending_requests(), vec![request.sequence]);
    let Event::Returned { sequence, value } = session
        .receive(frame(call.id, Message::Return(Some(Value::Int(40)))))
        .unwrap()
    else {
        panic!("expected return")
    };
    let Execution::AwaitingHost(next) = vm.resume(sequence, value).unwrap() else {
        panic!("expected notify")
    };
    assert_eq!(
        vm.resume(next.sequence, None).unwrap(),
        Execution::Completed(Some(Value::Int(42)))
    );
}

#[test]
fn vm_callback_trap_and_unsupported_host_call_abort_original_turn() {
    use nexa::{binary, vm::Execution, Op, RestrictionMode, RestrictionTarget};
    for restricted in [true, false] {
        let (mut vm, entry, config) = callback_vm();
        let function = config.callbacks[if restricted { 0 } else { 1 }].id;
        let mut session = ready(config);
        let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
            panic!("expected host request")
        };
        let call = session.begin_host_call(&vm, &request).unwrap();
        if restricted {
            vm.restrict_opcode(
                None,
                RestrictionTarget::Opcode(binary::opcode_tag(&Op::Add(Type::Int))),
                RestrictionMode::Trap,
            )
            .unwrap();
        }
        let error = session
            .dispatch_callback(
                &mut vm,
                frame(
                    2,
                    Message::Callback {
                        parent: call.id,
                        function,
                        args: vec![Value::Int(2)],
                    },
                ),
            )
            .unwrap_err();
        assert!(
            error.contains(if restricted {
                "restricted opcode"
            } else {
                "non-suspending"
            }),
            "{error}"
        );
        assert!(vm.pending_requests().is_empty());
        assert!(session
            .receive(frame(call.id, Message::Return(Some(Value::Int(40)))))
            .is_err());
        assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(0)));
    }
}

#[test]
fn vm_callback_result_can_finish_original_host_call() {
    use nexa::vm::Execution;
    let (mut vm, entry, config) = callback_vm();
    let function = config.callbacks[0].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected host request")
    };
    let call = session.begin_host_call(&vm, &request).unwrap();
    let reply = session
        .dispatch_callback(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap();
    assert_eq!(
        reply,
        frame(2, Message::CallbackReturn(Some(Value::Int(25))))
    );
    let Event::Returned { sequence, value } = session
        .receive(frame(call.id, Message::Return(Some(Value::Int(25)))))
        .unwrap()
    else {
        panic!("expected return")
    };
    let Execution::AwaitingHost(next) = vm.resume(sequence, value).unwrap() else {
        panic!("expected notify")
    };
    assert_eq!(next.args, vec![Value::Int(25)]);
    assert_eq!(
        vm.resume(next.sequence, None).unwrap(),
        Execution::Completed(Some(Value::Int(27)))
    );
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(25)));
}

fn waiting_callback_vm() -> (nexa::vm::Vm, Id, Id, Configuration) {
    waiting_callback_vm_with_limits(nexa::vm::Limits::default())
}

fn waiting_callback_vm_with_limits(
    limits: nexa::vm::Limits,
) -> (nexa::vm::Vm, Id, Id, Configuration) {
    use nexa::{binary, contracts, linker::Program, vm::Vm};
    let registry = contracts::parse(include_str!("fixtures/host.rows")).unwrap();
    let source = format!(
        "{}\n{}",
        include_str!("fixtures/host.nxsh"),
        r#"
export async fn AwaitEvaluate() int {
    count = 20;
    int answer = await demo::Double(count);
    return count + answer;
}
export fn Update(int value) {
    count = value;
}
async fn BridgeWaiting(int delta) int {
    count = count + delta;
    return count;
}
fn BridgeWaitingSync(int delta) int {
    count = count + delta;
    return count;
}
async fn BridgeSuspending(int delta) int {
    count = count + delta;
    return await demo::Double(count);
}
async fn BridgeTwice(int delta) int {
    int first = await BridgeSuspending(delta);
    int second = await demo::Double(first);
    count = count + second;
    return count;
}
async fn BridgeTrap(int delta) int {
    count = count + delta;
    int answer = await demo::Double(count);
    count = count + 99;
    return 10 / answer;
}
fn BridgeSyncHelper(int value) int {
    return demo::Double(value);
}
async fn BridgeSyncWait(int delta) int {
    count = count + delta;
    int answer = BridgeSyncHelper(count);
    count = answer;
    return count;
}
async fn BridgeLong(int delta) int {
    count = count + delta;
    count = count + delta;
    count = count + delta;
    count = count + delta;
    count = count + delta;
    count = count + delta;
    count = count + delta;
    count = count + delta;
    return count;
}
"#
    );
    let module = nexa_compiler::compiler::compile_with_registry(
        &[nexa_compiler::compiler::formatter::format(&source)
            .unwrap()
            .as_str()],
        false,
        &[],
        &registry,
    )
    .unwrap();
    let entry = module
        .functions
        .iter()
        .find(|f| f.name == "AwaitEvaluate")
        .unwrap()
        .id;
    let exclusive = module
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap()
        .id;
    let host = registry
        .function(nexa::contracts::function_id("demo", "Double"))
        .unwrap();
    let callbacks = [
        "BridgeWaiting",
        "BridgeWaitingSync",
        "BridgeSuspending",
        "BridgeTwice",
        "BridgeTrap",
        "BridgeSyncWait",
        "BridgeLong",
    ]
    .into_iter()
    .map(|name| {
        let f = module.functions.iter().find(|f| f.name == name).unwrap();
        Contract {
            id: f.id,
            name: f.name.clone(),
            asynchronous: f.asynchronous,
            signature: f.signature.clone(),
        }
    })
    .collect();
    let config = Configuration {
        functions: vec![Contract {
            id: host.id,
            name: host.name.clone(),
            asynchronous: true,
            signature: host.signature.clone(),
        }],
        callbacks,
    };
    let bytes = binary::encode(&module).unwrap();
    let vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        limits,
    )
    .unwrap();
    (vm, entry, exclusive, config)
}

#[test]
fn waiting_callback_commits_in_original_task_without_resuming_parent() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let async_callback = config.callbacks[0].id;
    let sync_callback = config.callbacks[1].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected awaited host request")
    };
    let call = session.begin_host_call(&vm, &request).unwrap();
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(20)));
    vm.invoke("Update", &[Value::Int(30)]).unwrap();
    vm.set_shared_fuel_budget(Some(100));
    for (id, function, delta, expected) in [(2, async_callback, 5, 35), (4, sync_callback, 2, 37)] {
        let reply = session
            .dispatch_callback(
                &mut vm,
                frame(
                    id,
                    Message::Callback {
                        parent: call.id,
                        function,
                        args: vec![Value::Int(delta)],
                    },
                ),
            )
            .unwrap();
        assert_eq!(
            reply,
            frame(id, Message::CallbackReturn(Some(Value::Int(expected))))
        );
        assert_eq!(vm.pending_requests(), vec![request.sequence]);
        assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(expected)));
    }
    assert!(vm.shared_fuel_remaining().unwrap() < 100);
    let Event::Returned { sequence, value } = session
        .receive(frame(call.id, Message::Return(Some(Value::Int(5)))))
        .unwrap()
    else {
        panic!("expected parent return")
    };
    assert_eq!(
        vm.resume(sequence, value).unwrap(),
        Execution::Completed(Some(Value::Int(42)))
    );
}

#[test]
fn waiting_callback_trap_rolls_back_only_callback_turn() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let successful = config.callbacks[0].id;
    let suspending = config.callbacks[2].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected awaited host request")
    };
    let call = session.begin_host_call(&vm, &request).unwrap();
    vm.invoke("Update", &[Value::Int(30)]).unwrap();
    assert_eq!(
        session
            .dispatch_callback(
                &mut vm,
                frame(
                    2,
                    Message::Callback {
                        parent: call.id,
                        function: successful,
                        args: vec![Value::Int(5)]
                    }
                )
            )
            .unwrap(),
        frame(2, Message::CallbackReturn(Some(Value::Int(35))))
    );
    let error = session
        .dispatch_callback(
            &mut vm,
            frame(
                4,
                Message::Callback {
                    parent: call.id,
                    function: suspending,
                    args: vec![Value::Int(100)],
                },
            ),
        )
        .unwrap_err();
    assert!(error.contains("non-suspending"), "{error}");
    assert!(vm.pending_requests().is_empty());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(35)));
    assert!(session
        .receive(frame(call.id, Message::Return(Some(Value::Int(7)))))
        .is_err());
}

#[test]
fn waiting_callback_cannot_interrupt_exclusive_turn() {
    use nexa::vm::Execution;
    let (mut vm, entry, exclusive, config) = waiting_callback_vm();
    let function = config.callbacks[0].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected awaited host request")
    };
    let call = session.begin_host_call(&vm, &request).unwrap();
    let Execution::AwaitingHost(other) = vm.start(exclusive, &[]).unwrap() else {
        panic!("expected exclusive host request")
    };
    let reply = session
        .dispatch_callback(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap();
    assert!(matches!(reply.message, Message::Error(ref error) if error.contains("exclusive turn")));
    assert_eq!(
        vm.pending_requests(),
        vec![request.sequence, other.sequence]
    );
    vm.reject(other.sequence).unwrap();
    let reply = session
        .dispatch_callback(
            &mut vm,
            frame(
                4,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap();
    assert_eq!(
        reply,
        frame(4, Message::CallbackReturn(Some(Value::Int(25))))
    );
    vm.reject(request.sequence).unwrap();
    assert_eq!(
        session.prune(&vm.pending_requests()),
        vec![frame(call.id, Message::Cancel)]
    );
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(25)));
}

#[test]
fn waiting_callback_rejects_mismatched_async_contract() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, mut config) = waiting_callback_vm();
    let function = config.callbacks[0].id;
    config.callbacks[0].asynchronous = false;
    let mut session = ready(config);
    let Execution::AwaitingHost(request) = vm.start(entry, &[]).unwrap() else {
        panic!("expected awaited host request")
    };
    let call = session.begin_host_call(&vm, &request).unwrap();
    let reply = session
        .dispatch_callback(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap();
    assert!(matches!(reply.message, Message::Error(_)));
    assert_eq!(vm.pending_requests(), vec![request.sequence]);
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(20)));
    vm.reject(request.sequence).unwrap();
}

#[test]
fn waiting_callback_keeps_original_virtual_stack_waiting() {
    use nexa::{
        binary, contracts,
        execution::{ContextMember, VStackDescriptor, Visibility},
        linker::Program,
        vm::{Execution, Limits, Vm},
        DescriptorRef, Op, State, Storage, SymbolVersion,
    };
    let registry = contracts::parse(include_str!("fixtures/host.rows")).unwrap();
    let source = r#"@use demo "demo"
state int count = 0;
async fn Work() int {
    count = 20;
    return await demo::Double(count);
}
async fn BridgeWaiting(int delta) int {
    count = count + delta;
    return count;
}
async fn BridgeStackSuspend(int delta) int {
    count = count + delta;
    return await demo::Double(count);
}
export fn StartWorker() {}
export fn Exclusive() int {
    return demo::Double(1);
}
export fn Status() int {
    return 0;
}
export fn Read() int {
    return count;
}
component Main() {
    viewnml {
        <testRoot/>
    }
}
"#;
    let mut module = nexa_compiler::compiler::compile_with_registry(
        &[nexa_compiler::compiler::formatter::format(source)
            .unwrap()
            .as_str()],
        false,
        &[],
        &registry,
    )
    .unwrap();
    let work = module
        .functions
        .iter()
        .find(|f| f.name == "Work")
        .unwrap()
        .id;
    let stack = Id::symbol("vstack", "Worker");
    module.execution.vstacks.push(VStackDescriptor {
        id: stack,
        name: "Worker".into(),
        version: SymbolVersion::INITIAL,
        entry: work,
        members: vec![ContextMember {
            target: work,
            visibility: Visibility::Public,
        }],
    });
    let worker = module.states.len() as u64;
    let ty = Type::Reference(ReferenceType::VStack(DescriptorRef {
        module: None,
        name: "Worker".into(),
        version: SymbolVersion::INITIAL,
    }));
    module.states.push(State {
        name: "worker".into(),
        initial: Value::zero(ty),
        storage: Storage::State,
    });
    for f in &mut module.functions {
        f.code = match f.name.as_str() {
            "StartWorker" => vec![
                Op::VStackCreate(stack),
                Op::StoreState(worker),
                Op::LoadState(worker),
                Op::VStackStart,
                Op::Return,
            ],
            "Status" => vec![Op::LoadState(worker), Op::VStackStatus, Op::Return],
            _ => continue,
        };
    }
    let f = module
        .functions
        .iter()
        .find(|f| f.name == "BridgeWaiting")
        .unwrap();
    let function = f.id;
    let suspended = module
        .functions
        .iter()
        .find(|f| f.name == "BridgeStackSuspend")
        .unwrap();
    let suspended_id = suspended.id;
    let host = registry
        .function(nexa::contracts::function_id("demo", "Double"))
        .unwrap();
    let exclusive = module
        .functions
        .iter()
        .find(|f| f.name == "Exclusive")
        .unwrap()
        .id;
    let config = Configuration {
        functions: vec![Contract {
            id: host.id,
            name: host.name.clone(),
            asynchronous: true,
            signature: host.signature.clone(),
        }],
        callbacks: vec![
            Contract {
                id: f.id,
                name: f.name.clone(),
                asynchronous: true,
                signature: f.signature.clone(),
            },
            Contract {
                id: suspended.id,
                name: suspended.name.clone(),
                asynchronous: true,
                signature: suspended.signature.clone(),
            },
        ],
    };
    let mut session = ready(config.clone());
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    vm.invoke("StartWorker", &[]).unwrap();
    let Some(Execution::AwaitingHost(request)) = vm.poll().unwrap() else {
        panic!("expected stack host request")
    };
    let call = session.begin_host_call(&vm, &request).unwrap();
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(4)));
    let reply = session
        .dispatch_callback(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap();
    assert_eq!(
        reply,
        frame(2, Message::CallbackReturn(Some(Value::Int(25))))
    );
    assert_eq!(vm.pending_requests(), vec![request.sequence]);
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(4)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(25)));
    let CallbackProgress::Suspended(Execution::AwaitingHost(child)) = session
        .dispatch_callback_step(
            &mut vm,
            frame(
                4,
                Message::Callback {
                    parent: call.id,
                    function: suspended_id,
                    args: vec![Value::Int(2)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected V-Stack callback suspension")
    };
    assert_eq!(child.args, vec![Value::Int(27)]);
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(4)));
    assert_eq!(
        session
            .resume_callback(&mut vm, 4, child.sequence, Some(Value::Int(54)))
            .unwrap(),
        CallbackProgress::Reply(frame(4, Message::CallbackReturn(Some(Value::Int(54)))))
    );
    assert_eq!(vm.pending_requests(), vec![request.sequence]);
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(4)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(27)));
    let Event::Returned { sequence, value } = session
        .receive(frame(call.id, Message::Return(Some(Value::Int(42)))))
        .unwrap()
    else {
        panic!("expected parent return")
    };
    assert_eq!(
        vm.resume(sequence, value).unwrap(),
        Execution::Completed(None)
    );
    assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(5)));

    // An unrelated exclusive turn blocks cancellation of a waiting V-Stack.
    // Both sessions must lose their wire grants immediately, before VM cleanup.
    use nexa::bridge::{Dispatch, Dispatcher};
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config.clone());
    open_dispatcher_session(&mut dispatcher, 2, config.clone());
    dispatcher.vm_mut().invoke("StartWorker", &[]).unwrap();
    let Some(Execution::AwaitingHost(root)) = dispatcher.vm_mut().poll().unwrap() else {
        panic!("expected stack request")
    };
    let Dispatch::Send(1, root_call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected root call")
    };
    let out = dispatcher
        .receive(
            1,
            frame(
                2,
                Message::Callback {
                    parent: root_call.id,
                    function: suspended_id,
                    args: vec![Value::Int(2)],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(child))] = out.as_slice() else {
        panic!("expected callback request")
    };
    let Dispatch::Send(2, child_call) = dispatcher.begin(2, child).unwrap() else {
        panic!("expected child call")
    };
    let Execution::AwaitingHost(other) = dispatcher.vm_mut().start(exclusive, &[]).unwrap() else {
        panic!("expected exclusive request")
    };
    assert_eq!(
        dispatcher.cancel(root.sequence).unwrap(),
        vec![
            Dispatch::Send(1, frame(root_call.id, Message::Cancel)),
            Dispatch::Send(2, frame(child_call.id, Message::Cancel))
        ]
    );
    assert!(dispatcher.cleanup_pending());
    assert!(dispatcher.vm().pending_requests().contains(&root.sequence));
    assert!(!dispatcher.can_resume_provider(child.sequence));
    assert!(dispatcher.begin(2, child).is_err());
    dispatcher.vm_mut().reject(other.sequence).unwrap();
    // The VM itself drains the deferred cancellation at rollback, before any
    // subsequent dispatcher call. Committed callback state remains intact.
    assert!(!dispatcher.cleanup_pending());
    assert!(dispatcher.vm().pending_requests().is_empty());
    assert!(dispatcher.reconcile().is_empty());
    assert_eq!(
        dispatcher.vm_mut().invoke("Status", &[]).unwrap(),
        Some(Value::Int(7))
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("Read", &[]).unwrap(),
        Some(Value::Int(22))
    );
    drop(dispatcher);

    // Both an implicit Drop and an explicit close_all followed by Drop must
    // retain blocked cancellation across the dispatcher's lifetime. Exercise
    // the commit and rollback of an unrelated exclusive turn respectively.
    for close_first in [false, true] {
        let root;
        let child;
        let other;
        {
            let mut dispatcher = Dispatcher::new(&mut vm);
            open_dispatcher_session(&mut dispatcher, 1, config.clone());
            open_dispatcher_session(&mut dispatcher, 2, config.clone());
            dispatcher.vm_mut().invoke("StartWorker", &[]).unwrap();
            let Some(Execution::AwaitingHost(request)) = dispatcher.vm_mut().poll().unwrap() else {
                panic!("expected stack request")
            };
            root = request;
            let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
                panic!("expected root call")
            };
            let out = dispatcher
                .receive(
                    1,
                    frame(
                        2,
                        Message::Callback {
                            parent: call.id,
                            function: suspended_id,
                            args: vec![Value::Int(2)],
                        },
                    ),
                )
                .unwrap();
            let [Dispatch::Execution(Execution::AwaitingHost(request))] = out.as_slice() else {
                panic!("expected callback request")
            };
            child = request.clone();
            dispatcher.begin(2, &child).unwrap();
            let Execution::AwaitingHost(request) =
                dispatcher.vm_mut().start(exclusive, &[]).unwrap()
            else {
                panic!("expected exclusive request")
            };
            other = request;
            if close_first {
                assert_eq!(
                    dispatcher.close_all(),
                    vec![
                        Dispatch::Send(1, frame(0, Message::Close)),
                        Dispatch::Closed(1),
                        Dispatch::Send(2, frame(0, Message::Close)),
                        Dispatch::Closed(2)
                    ]
                );
                assert!(dispatcher.cleanup_pending());
            }
        }
        assert!(vm.pending_requests().contains(&root.sequence));
        assert!(vm.pending_requests().contains(&child.sequence));
        assert!(vm.pending_requests().contains(&other.sequence));
        // A new dispatcher cannot adopt an already cancelled request.
        {
            let mut dispatcher = Dispatcher::new(&mut vm);
            open_dispatcher_session(&mut dispatcher, 1, config.clone());
            assert!(dispatcher.begin(1, &child).is_err());
            assert!(!dispatcher.can_resume_provider(child.sequence));
        }
        if close_first {
            vm.reject(other.sequence).unwrap();
        } else {
            assert_eq!(
                vm.resume(other.sequence, Some(Value::Int(2))).unwrap(),
                Execution::Completed(Some(Value::Int(2)))
            );
        }
        assert!(vm.pending_requests().is_empty());
        assert!(vm.resume(child.sequence, Some(Value::Int(44))).is_err());
        assert_eq!(vm.invoke("Status", &[]).unwrap(), Some(Value::Int(7)));
        assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(22)));
    }
}

#[test]
fn suspending_callback_keeps_parent_and_resumes_only_its_own_frames() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let function = config.callbacks[3].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(parent) = vm.start(entry, &[]).unwrap() else {
        panic!("expected parent request")
    };
    let call = session.begin_host_call(&vm, &parent).unwrap();
    vm.invoke("Update", &[Value::Int(30)]).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(first)) = session
        .dispatch_callback_step(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected first callback await")
    };
    assert_eq!(first.args, vec![Value::Int(35)]);
    assert_ne!(first.sequence, parent.sequence);
    assert!(vm.pending_requests().contains(&parent.sequence));
    assert!(vm.pending_requests().contains(&first.sequence));
    assert!(session.prune(&vm.pending_requests()).is_empty());
    assert!(vm.resume(first.sequence, Some(Value::Int(70))).is_err());
    assert!(vm.resume(parent.sequence, Some(Value::Int(1))).is_err());
    assert!(session
        .resume_callback(&mut vm, 2, parent.sequence, Some(Value::Int(70)))
        .is_err());
    assert!(session
        .resume_callback(&mut vm, 2, first.sequence, Some(Value::Bool(true)))
        .is_err());
    assert!(session.complete_callback(2, Some(Value::Int(70))).is_err());
    assert!(session
        .receive(frame(call.id, Message::Return(Some(Value::Int(1)))))
        .is_err());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(35)));
    vm.invoke("Update", &[Value::Int(40)]).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(second)) = session
        .resume_callback(&mut vm, 2, first.sequence, Some(Value::Int(70)))
        .unwrap()
    else {
        panic!("expected second callback await")
    };
    assert_eq!(second.args, vec![Value::Int(70)]);
    assert_ne!(first.sequence, second.sequence);
    assert!(session
        .resume_callback(&mut vm, 2, first.sequence, Some(Value::Int(70)))
        .is_err());
    vm.invoke("Update", &[Value::Int(50)]).unwrap();
    assert_eq!(
        session
            .resume_callback(&mut vm, 2, second.sequence, Some(Value::Int(140)))
            .unwrap(),
        CallbackProgress::Reply(frame(2, Message::CallbackReturn(Some(Value::Int(190)))))
    );
    assert_eq!(vm.pending_requests(), vec![parent.sequence]);
    let Event::Returned { sequence, value } = session
        .receive(frame(call.id, Message::Return(Some(Value::Int(5)))))
        .unwrap()
    else {
        panic!("expected parent return")
    };
    assert_eq!(
        vm.resume(sequence, value).unwrap(),
        Execution::Completed(Some(Value::Int(195)))
    );
}

#[test]
fn suspending_callback_cancellation_discards_both_requests_but_not_committed_turn() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let function = config.callbacks[2].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(parent) = vm.start(entry, &[]).unwrap() else {
        panic!("expected parent request")
    };
    let call = session.begin_host_call(&vm, &parent).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(child)) = session
        .dispatch_callback_step(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected callback await")
    };
    assert!(session.receive(frame(2, Message::Cancel)).is_err());
    assert_eq!(
        session
            .cancel_running_callback(&mut vm, frame(2, Message::Cancel))
            .unwrap(),
        frame(call.id, Message::Cancel)
    );
    assert!(vm.pending_requests().is_empty());
    assert!(vm.resume(child.sequence, Some(Value::Int(50))).is_err());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(25)));
    assert!(session
        .receive(frame(call.id, Message::Return(Some(Value::Int(1)))))
        .is_err());
}

#[test]
fn suspending_callback_trap_rolls_back_only_the_current_turn() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let function = config.callbacks[4].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(parent) = vm.start(entry, &[]).unwrap() else {
        panic!("expected parent request")
    };
    let call = session.begin_host_call(&vm, &parent).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(child)) = session
        .dispatch_callback_step(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected callback await")
    };
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(25)));
    assert!(session
        .resume_callback(&mut vm, 2, child.sequence, Some(Value::Int(0)))
        .is_err());
    assert!(vm.pending_requests().is_empty());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(25)));
    assert!(session
        .receive(frame(call.id, Message::Return(Some(Value::Int(1)))))
        .is_err());
}

#[test]
fn suspending_callback_sync_child_retains_exclusive_turn_until_cancelled() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let function = config.callbacks[5].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(parent) = vm.start(entry, &[]).unwrap() else {
        panic!("expected parent request")
    };
    let call = session.begin_host_call(&vm, &parent).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(child)) = session
        .dispatch_callback_step(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected synchronous callback child")
    };
    assert_eq!(child.args, vec![Value::Int(25)]);
    assert!(vm.invoke("Read", &[]).is_err());
    vm.reject(parent.sequence).unwrap();
    assert!(vm.pending_requests().is_empty());
    assert_eq!(
        session.prune(&vm.pending_requests()),
        vec![frame(call.id, Message::Cancel)]
    );
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(20)));
}

#[test]
fn suspending_callback_quantum_pause_resumes_through_its_session() {
    use nexa::vm::{Execution, Limits};
    let (mut vm, entry, _, config) = waiting_callback_vm_with_limits(Limits {
        fuel: 10,
        ..Limits::default()
    });
    let function = config.callbacks[6].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(parent) = vm.start(entry, &[]).unwrap() else {
        panic!("expected parent request")
    };
    let call = session.begin_host_call(&vm, &parent).unwrap();
    let mut step = session
        .dispatch_callback_step(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(1)],
                },
            ),
        )
        .unwrap();
    assert_eq!(step, CallbackProgress::Suspended(Execution::Paused));
    assert_eq!(vm.pending_requests(), vec![parent.sequence]);
    assert!(vm.resume_execution().is_err());
    assert!(session.prune(&vm.pending_requests()).is_empty());
    for _ in 0..10 {
        if step != CallbackProgress::Suspended(Execution::Paused) {
            break;
        }
        step = session.resume_callback_execution(&mut vm, 2).unwrap();
    }
    assert_eq!(
        step,
        CallbackProgress::Reply(frame(2, Message::CallbackReturn(Some(Value::Int(28)))))
    );
    assert_eq!(vm.pending_requests(), vec![parent.sequence]);
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(28)));
}

#[test]
fn nested_bridge_calls_restore_callbacks_in_lifo_order() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let function = config.callbacks[2].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(root) = vm.start(entry, &[]).unwrap() else {
        panic!("expected root request")
    };
    let root_call = session.begin_host_call(&vm, &root).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(child)) = session
        .dispatch_callback_step(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: root_call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected nested host request")
    };
    let child_call = session.begin_host_call(&vm, &child).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(grandchild)) = session
        .dispatch_callback_step(
            &mut vm,
            frame(
                4,
                Message::Callback {
                    parent: child_call.id,
                    function,
                    args: vec![Value::Int(2)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected innermost host request")
    };
    let grandchild_call = session.begin_host_call(&vm, &grandchild).unwrap();
    assert_eq!(grandchild.args, vec![Value::Int(27)]);
    assert_eq!(vm.pending_requests().len(), 3);
    assert!(session.prune(&vm.pending_requests()).is_empty());
    assert!(session
        .receive(frame(root_call.id, Message::Return(Some(Value::Int(1)))))
        .is_err());
    assert!(session
        .receive(frame(child_call.id, Message::Return(Some(Value::Int(1)))))
        .is_err());
    assert!(vm
        .resume(grandchild.sequence, Some(Value::Int(54)))
        .is_err());
    assert!(session
        .resume_callback(&mut vm, 2, grandchild.sequence, Some(Value::Int(54)))
        .is_err());
    assert!(session
        .resume_callback(&mut vm, 4, child.sequence, Some(Value::Int(54)))
        .is_err());
    assert!(session
        .resume_callback(&mut vm, 4, grandchild.sequence, Some(Value::Bool(true)))
        .is_err());
    let Event::Returned { sequence, value } = session
        .receive(frame(
            grandchild_call.id,
            Message::Return(Some(Value::Int(54))),
        ))
        .unwrap()
    else {
        panic!("expected grandchild result")
    };
    assert_eq!(
        session
            .resume_callback(&mut vm, 4, sequence, value)
            .unwrap(),
        CallbackProgress::Reply(frame(4, Message::CallbackReturn(Some(Value::Int(54)))))
    );
    assert_eq!(vm.pending_requests(), vec![child.sequence, root.sequence]);
    let Event::Returned { sequence, value } = session
        .receive(frame(child_call.id, Message::Return(Some(Value::Int(60)))))
        .unwrap()
    else {
        panic!("expected nested result")
    };
    assert_eq!(
        session
            .resume_callback(&mut vm, 2, sequence, value)
            .unwrap(),
        CallbackProgress::Reply(frame(2, Message::CallbackReturn(Some(Value::Int(60)))))
    );
    assert_eq!(vm.pending_requests(), vec![root.sequence]);
    let Event::Returned { sequence, value } = session
        .receive(frame(root_call.id, Message::Return(Some(Value::Int(7)))))
        .unwrap()
    else {
        panic!("expected root result")
    };
    assert_eq!(
        vm.resume(sequence, value).unwrap(),
        Execution::Completed(Some(Value::Int(34)))
    );
    assert!(vm.pending_requests().is_empty());
}

#[test]
fn nested_bridge_cancellation_invalidates_all_levels_across_sessions() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let function = config.callbacks[2].id;
    let mut outer = ready(config.clone());
    let mut inner = ready(config);
    let Execution::AwaitingHost(root) = vm.start(entry, &[]).unwrap() else {
        panic!("expected root request")
    };
    let root_call = outer.begin_host_call(&vm, &root).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(child)) = outer
        .dispatch_callback_step(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: root_call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected nested host request")
    };
    let child_call = inner.begin_host_call(&vm, &child).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(grandchild)) = inner
        .dispatch_callback_step(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: child_call.id,
                    function,
                    args: vec![Value::Int(2)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected innermost host request")
    };
    assert!(outer.prune(&vm.pending_requests()).is_empty());
    assert!(inner.prune(&vm.pending_requests()).is_empty());
    assert!(outer
        .resume_callback(&mut vm, 2, grandchild.sequence, Some(Value::Int(1)))
        .is_err());
    assert_eq!(
        outer
            .cancel_running_callback(&mut vm, frame(2, Message::Cancel))
            .unwrap(),
        frame(root_call.id, Message::Cancel)
    );
    assert!(vm.pending_requests().is_empty());
    assert_eq!(
        inner.prune(&vm.pending_requests()),
        vec![frame(child_call.id, Message::Cancel)]
    );
    assert!(inner
        .resume_callback(&mut vm, 2, grandchild.sequence, Some(Value::Int(1)))
        .is_err());
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(27)));
}

#[test]
fn nested_synchronous_bridge_call_keeps_enclosing_turn() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let outer_function = config.callbacks[5].id;
    let inner_function = config.callbacks[1].id;
    let mut synchronous = config.clone();
    synchronous.functions[0].asynchronous = false;
    let mut outer = ready(config);
    let mut inner = ready(synchronous);
    let Execution::AwaitingHost(root) = vm.start(entry, &[]).unwrap() else {
        panic!("expected root request")
    };
    let root_call = outer.begin_host_call(&vm, &root).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(child)) = outer
        .dispatch_callback_step(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: root_call.id,
                    function: outer_function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected synchronous child request")
    };
    let child_call = inner.begin_host_call(&vm, &child).unwrap();
    assert_eq!(
        inner
            .dispatch_callback(
                &mut vm,
                frame(
                    2,
                    Message::Callback {
                        parent: child_call.id,
                        function: inner_function,
                        args: vec![Value::Int(2)]
                    }
                )
            )
            .unwrap(),
        frame(2, Message::CallbackReturn(Some(Value::Int(27))))
    );
    assert!(vm.invoke("Read", &[]).is_err());
    let Event::Returned { sequence, value } = inner
        .receive(frame(child_call.id, Message::Return(Some(Value::Int(42)))))
        .unwrap()
    else {
        panic!("expected child result")
    };
    assert_eq!(
        outer.resume_callback(&mut vm, 2, sequence, value).unwrap(),
        CallbackProgress::Reply(frame(2, Message::CallbackReturn(Some(Value::Int(42)))))
    );
    assert_eq!(vm.pending_requests(), vec![root.sequence]);
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(42)));
}

#[test]
fn nested_legacy_callback_cannot_inherit_suspension_permission() {
    use nexa::vm::Execution;
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let function = config.callbacks[2].id;
    let mut session = ready(config);
    let Execution::AwaitingHost(root) = vm.start(entry, &[]).unwrap() else {
        panic!("expected root request")
    };
    let root_call = session.begin_host_call(&vm, &root).unwrap();
    let CallbackProgress::Suspended(Execution::AwaitingHost(child)) = session
        .dispatch_callback_step(
            &mut vm,
            frame(
                2,
                Message::Callback {
                    parent: root_call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap()
    else {
        panic!("expected nested host request")
    };
    let child_call = session.begin_host_call(&vm, &child).unwrap();
    let error = session
        .dispatch_callback(
            &mut vm,
            frame(
                4,
                Message::Callback {
                    parent: child_call.id,
                    function,
                    args: vec![Value::Int(2)],
                },
            ),
        )
        .unwrap_err();
    assert!(error.contains("NBP callback requires non-suspending execution"));
    assert!(vm.pending_requests().is_empty());
    assert_eq!(
        session.prune(&vm.pending_requests()),
        vec![frame(root_call.id, Message::Cancel)]
    );
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(25)));
}

fn open_dispatcher_session(
    dispatcher: &mut nexa::bridge::Dispatcher<'_>,
    session: u64,
    config: Configuration,
) {
    use nexa::bridge::Dispatch;
    assert_eq!(
        dispatcher.open(session, config.clone()).unwrap(),
        Dispatch::Send(session, frame(0, Message::Hello))
    );
    assert_eq!(
        dispatcher
            .receive(session, frame(0, Message::Hello))
            .unwrap(),
        vec![Dispatch::Send(session, frame(0, Message::Config(config)))]
    );
}

#[test]
fn dispatcher_routes_nested_results_across_sessions_and_ordinary_provider() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let function = config.callbacks[2].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config.clone());
    open_dispatcher_session(&mut dispatcher, 2, config);
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root request")
    };
    let Dispatch::Send(1, root_call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    assert!(dispatcher.begin(2, &root).is_err());
    let out = dispatcher
        .receive(
            1,
            frame(
                2,
                Message::Callback {
                    parent: root_call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(child))] = out.as_slice() else {
        panic!("expected child")
    };
    let Dispatch::Send(2, child_call) = dispatcher.begin(2, child).unwrap() else {
        panic!("expected child call")
    };
    assert!(!dispatcher.can_resume_provider(child.sequence));
    assert!(dispatcher
        .resume_host(child.sequence, Some(Value::Int(9)))
        .is_err());
    let out = dispatcher
        .receive(
            2,
            frame(
                2,
                Message::Callback {
                    parent: child_call.id,
                    function,
                    args: vec![Value::Int(2)],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(grandchild))] = out.as_slice() else {
        panic!("expected provider request")
    };
    assert!(dispatcher.can_resume_provider(grandchild.sequence));
    assert!(dispatcher
        .resume_nsi(grandchild.sequence, Some(Value::Int(54)))
        .is_err());
    assert_eq!(
        dispatcher
            .resume_host(grandchild.sequence, Some(Value::Int(54)))
            .unwrap(),
        vec![Dispatch::Send(
            2,
            frame(2, Message::CallbackReturn(Some(Value::Int(54))))
        )]
    );
    assert_eq!(
        dispatcher
            .receive(
                2,
                frame(child_call.id, Message::Return(Some(Value::Int(60))))
            )
            .unwrap(),
        vec![Dispatch::Send(
            1,
            frame(2, Message::CallbackReturn(Some(Value::Int(60))))
        )]
    );
    assert_eq!(
        dispatcher
            .receive(1, frame(root_call.id, Message::Return(Some(Value::Int(7)))))
            .unwrap(),
        vec![Dispatch::Execution(Execution::Completed(Some(Value::Int(
            34
        ))))]
    );
    assert!(dispatcher.vm().pending_requests().is_empty());
}

#[test]
fn dispatcher_defers_reply_without_consuming_it_during_unrelated_exclusive_turn() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, entry, exclusive, config) = waiting_callback_vm();
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config);
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    let Execution::AwaitingHost(other) = dispatcher.vm_mut().start(exclusive, &[]).unwrap() else {
        panic!("expected other")
    };
    let response = frame(call.id, Message::Return(Some(Value::Int(22))));
    assert_eq!(
        dispatcher.receive(1, response.clone()).unwrap(),
        vec![Dispatch::Deferred(1, response.clone())]
    );
    assert_eq!(
        dispatcher.vm().pending_requests(),
        vec![root.sequence, other.sequence]
    );
    assert!(dispatcher.poll().unwrap().is_empty());
    dispatcher.vm_mut().reject(other.sequence).unwrap();
    assert_eq!(
        dispatcher.receive(1, response).unwrap(),
        vec![Dispatch::Execution(Execution::Completed(Some(Value::Int(
            42
        ))))]
    );
}

#[test]
fn dispatcher_disconnect_prunes_nested_sessions() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let function = config.callbacks[2].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config.clone());
    open_dispatcher_session(&mut dispatcher, 2, config.clone());
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    let out = dispatcher
        .receive(
            1,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(child))] = out.as_slice() else {
        panic!("expected child")
    };
    let Dispatch::Send(2, child_call) = dispatcher.begin(2, child).unwrap() else {
        panic!("expected nested call")
    };
    assert_eq!(
        dispatcher.disconnect(1),
        vec![
            Dispatch::Closed(1),
            Dispatch::Send(2, frame(child_call.id, Message::Cancel))
        ]
    );
    assert!(dispatcher.vm().pending_requests().is_empty());
    assert!(dispatcher.open(1, config).is_err());
    assert!(dispatcher
        .resume_host(child.sequence, Some(Value::Int(1)))
        .is_err());
    assert!(dispatcher.reconcile().is_empty());
}

#[test]
fn dispatcher_resumes_callback_quantum_not_root_execution() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::{Execution, Limits},
    };
    let (mut vm, entry, _, config) = waiting_callback_vm_with_limits(Limits {
        fuel: 10,
        ..Limits::default()
    });
    let function = config.callbacks[6].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config);
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    let mut out = dispatcher
        .receive(
            1,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![Value::Int(1)],
                },
            ),
        )
        .unwrap();
    assert_eq!(out, vec![Dispatch::CallbackPaused]);
    for _ in 0..10 {
        if out != vec![Dispatch::CallbackPaused] {
            break;
        }
        out = dispatcher.resume_paused().unwrap();
    }
    assert_eq!(
        out,
        vec![Dispatch::Send(
            1,
            frame(2, Message::CallbackReturn(Some(Value::Int(28))))
        )]
    );
    assert_eq!(dispatcher.vm().pending_requests(), vec![root.sequence]);
}

#[cfg(any(
    not(feature = "without-nsi"),
    all(not(feature = "without-network"), not(feature = "without-fetch")),
    not(feature = "without-fs")
))]
fn dispatcher_provider_vm(
    extra: &str,
    configure: impl FnOnce(&nexa::Module, &mut nexa::contracts::Registry),
) -> (nexa::vm::Vm, Id, Configuration) {
    use nexa::{
        binary, contracts,
        linker::Program,
        vm::{Limits, Vm},
    };
    let mut registry = contracts::parse(include_str!("fixtures/host.rows")).unwrap();
    let source = format!(
        "{}\n{}\n{}",
        "@use demo \"demo\"",
        extra,
        r#"
fn Main() {}
export async fn Entry() int {
    return await demo::Double(20);
}
"#
    );
    let module = nexa_compiler::compiler::compile_named_for_language(
        &[nexa_compiler::compiler::formatter::format(&source)
            .unwrap()
            .as_str()],
        false,
        None,
        &[],
        &registry,
        nexa::Language::PlusPlus,
    )
    .unwrap();
    configure(&module, &mut registry);
    let entry = module
        .functions
        .iter()
        .find(|f| f.name == "Entry")
        .unwrap()
        .id;
    let f = module
        .functions
        .iter()
        .find(|f| f.name == "ProviderCallback")
        .unwrap();
    let host = registry
        .function(nexa::contracts::function_id("demo", "Double"))
        .unwrap();
    let config = Configuration {
        functions: vec![Contract {
            id: host.id,
            name: host.name.clone(),
            asynchronous: true,
            signature: host.signature.clone(),
        }],
        callbacks: vec![Contract {
            id: f.id,
            name: f.name.clone(),
            asynchronous: f.asynchronous,
            signature: f.signature.clone(),
        }],
    };
    let vm = Vm::new(
        Program::link_with_registry(&binary::encode(&module).unwrap(), &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    (vm, entry, config)
}

#[cfg(all(not(feature = "without-network"), not(feature = "without-fetch")))]
#[test]
fn dispatcher_routes_network_provider_reply_without_bypassing_grants() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        network_contract::NetOp,
        vm::Execution,
    };
    let (mut vm, entry, config) = dispatcher_provider_vm(
        r#"@use std::fetch
async fn ProviderCallback() string {
    return await fetch::GetText("https://example.test/");
}"#,
        |_, _| {},
    );
    vm.register_network_provider(NetOp::FetchGetText, 2)
        .unwrap();
    vm.allow_connection("https://example.test:443").unwrap();
    let function = config.callbacks[0].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config);
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    let out = dispatcher
        .receive(
            1,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(child))] = out.as_slice() else {
        panic!("expected network provider")
    };
    assert_eq!(child.function, NetOp::FetchGetText.id());
    assert!(dispatcher.begin(1, child).is_err());
    assert_eq!(
        dispatcher
            .resume_host(child.sequence, Some(text("ok")))
            .unwrap(),
        vec![Dispatch::Send(
            1,
            frame(2, Message::CallbackReturn(Some(text("ok"))))
        )]
    );
    let out = dispatcher
        .receive(
            1,
            frame(
                4,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(child))] = out.as_slice() else {
        panic!("expected network provider")
    };
    dispatcher
        .vm_mut()
        .revoke_connection("https://example.test:443")
        .unwrap();
    assert_eq!(
        dispatcher.reconcile(),
        vec![Dispatch::Send(1, frame(call.id, Message::Cancel))]
    );
    assert!(dispatcher
        .resume_host(child.sequence, Some(text("stale")))
        .is_err());
}

#[cfg(not(feature = "without-fs"))]
#[test]
fn dispatcher_routes_external_filesystem_reply() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        fs_contract::FsOp,
        vm::Execution,
    };
    let (mut vm, entry, config) = dispatcher_provider_vm(
        r#"@use std::fs
async fn ProviderCallback() string {
    return fs::ReadText("/host/file");
}"#,
        |_, _| {},
    );
    vm.share_external_filesystem("/host", false, false, 1, FsOp::ReadFile.bit())
        .unwrap();
    let function = config.callbacks[0].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config);
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    let out = dispatcher
        .receive(
            1,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(child))] = out.as_slice() else {
        panic!("expected filesystem provider")
    };
    assert_eq!(child.function, FsOp::ReadText.id());
    assert_eq!(child.args, vec![text("1/file")]);
    assert!(dispatcher.begin(1, child).is_err());
    assert_eq!(
        dispatcher
            .resume_host(child.sequence, Some(text("file")))
            .unwrap(),
        vec![Dispatch::Send(
            1,
            frame(2, Message::CallbackReturn(Some(text("file"))))
        )]
    );
}

#[cfg(not(feature = "without-nsi"))]
#[test]
fn dispatcher_routes_nsi_channel_and_cancels_nsi_child_with_parent() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
        ModuleIdentity, Op,
    };
    let (mut vm, entry, config) = dispatcher_provider_vm(
        r#"#registryl 0x0001:0x0002 async Later@1.0 (int) -> int = NSI_LATER
async fn ProviderCallback() int {
    return await NSI_LATER(42);
}"#,
        |module, registry| {
            let contract = module
                .functions
                .iter()
                .flat_map(|f| &f.code)
                .find_map(|op| {
                    if let Op::AwaitNSI(contract) = op {
                        Some(contract.clone())
                    } else {
                        None
                    }
                })
                .unwrap();
            registry.register_nsi_function(contract.clone()).unwrap();
            registry
                .grant_nsi_function(ModuleIdentity::Application, &contract)
                .unwrap();
        },
    );
    let function = config.callbacks[0].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config);
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    let out = dispatcher
        .receive(
            1,
            frame(
                2,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingNSI(child))] = out.as_slice() else {
        panic!("expected NSI provider")
    };
    assert!(dispatcher
        .vm_mut()
        .resume_nsi(child.sequence, Some(Value::Int(42)))
        .is_err());
    assert!(dispatcher
        .resume_host(child.sequence, Some(Value::Int(42)))
        .is_err());
    assert_eq!(
        dispatcher
            .resume_nsi(child.sequence, Some(Value::Int(42)))
            .unwrap(),
        vec![Dispatch::Send(
            1,
            frame(2, Message::CallbackReturn(Some(Value::Int(42))))
        )]
    );
    let out = dispatcher
        .receive(
            1,
            frame(
                4,
                Message::Callback {
                    parent: call.id,
                    function,
                    args: vec![],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingNSI(child))] = out.as_slice() else {
        panic!("expected NSI provider")
    };
    dispatcher.vm_mut().cancel_task(root.sequence).unwrap();
    assert_eq!(
        dispatcher.reconcile(),
        vec![Dispatch::Send(1, frame(call.id, Message::Cancel))]
    );
    assert!(dispatcher.vm().pending_requests().is_empty());
    assert!(dispatcher
        .resume_nsi(child.sequence, Some(Value::Int(42)))
        .is_err());
}

#[test]
fn dispatcher_routes_direct_overrides_in_waiting_and_exclusive_callbacks() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    for callback in [2, 5] {
        let (mut vm, entry, _, config) = waiting_callback_vm();
        let function = config.callbacks[callback].id;
        let registry = nexa::contracts::parse(include_str!("fixtures/host.rows")).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        vm.register_host_override(
            registry.function(config.functions[0].id).unwrap(),
            move |request| {
                counter.fetch_add(1, Ordering::SeqCst);
                assert_eq!(request.args, vec![Value::Int(25)]);
                Ok(Some(Value::Int(50)))
            },
        )
        .unwrap();
        let mut dispatcher = Dispatcher::new(&mut vm);
        open_dispatcher_session(&mut dispatcher, 1, config);
        let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
            panic!("expected root")
        };
        let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
            panic!("expected call")
        };
        assert!(dispatcher.dispatch_host_override(&root).is_err());
        let out = dispatcher
            .receive(
                1,
                frame(
                    2,
                    Message::Callback {
                        parent: call.id,
                        function,
                        args: vec![Value::Int(5)],
                    },
                ),
            )
            .unwrap();
        let [Dispatch::Execution(Execution::AwaitingHost(child))] = out.as_slice() else {
            panic!("expected child")
        };
        assert!(dispatcher.vm_mut().dispatch_host_override(child).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            dispatcher.dispatch_host_override(child).unwrap(),
            Some(vec![Dispatch::Send(
                1,
                frame(2, Message::CallbackReturn(Some(Value::Int(50))))
            )])
        );
        assert!(dispatcher.dispatch_host_override(child).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(dispatcher.vm().pending_requests(), vec![root.sequence]);
    }
}

#[test]
fn dispatcher_override_failure_cancels_the_callback_without_retry() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    for invalid_result in [false, true] {
        let (mut vm, entry, _, config) = waiting_callback_vm();
        let function = config.callbacks[2].id;
        let registry = nexa::contracts::parse(include_str!("fixtures/host.rows")).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        vm.register_host_override(
            registry.function(config.functions[0].id).unwrap(),
            move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
                if invalid_result {
                    Ok(Some(Value::Bool(false)))
                } else {
                    Err("override failed".into())
                }
            },
        )
        .unwrap();
        let mut dispatcher = Dispatcher::new(&mut vm);
        open_dispatcher_session(&mut dispatcher, 1, config);
        let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
            panic!("expected root")
        };
        let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
            panic!("expected call")
        };
        let out = dispatcher
            .receive(
                1,
                frame(
                    2,
                    Message::Callback {
                        parent: call.id,
                        function,
                        args: vec![Value::Int(5)],
                    },
                ),
            )
            .unwrap();
        let [Dispatch::Execution(Execution::AwaitingHost(child))] = out.as_slice() else {
            panic!("expected child")
        };
        let result = dispatcher.dispatch_host_override(child).unwrap().unwrap();
        assert!(
            matches!(result.as_slice(), [Dispatch::Failed(sequence, _), Dispatch::Send(1, cancel)] if *sequence == child.sequence && cancel == &frame(call.id, Message::Cancel))
        );
        assert!(dispatcher.vm().pending_requests().is_empty());
        assert!(dispatcher.dispatch_host_override(child).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            dispatcher.vm_mut().invoke("Read", &[]).unwrap(),
            Some(Value::Int(25))
        );
    }
}

#[test]
fn dispatcher_cancel_provider_child_releases_all_nested_calls() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, entry, _, config) = waiting_callback_vm();
    let function = config.callbacks[2].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config.clone());
    open_dispatcher_session(&mut dispatcher, 2, config);
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root")
    };
    let Dispatch::Send(1, root_call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    let out = dispatcher
        .receive(
            1,
            frame(
                2,
                Message::Callback {
                    parent: root_call.id,
                    function,
                    args: vec![Value::Int(5)],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(child))] = out.as_slice() else {
        panic!("expected child")
    };
    let Dispatch::Send(2, child_call) = dispatcher.begin(2, child).unwrap() else {
        panic!("expected child call")
    };
    let out = dispatcher
        .receive(
            2,
            frame(
                2,
                Message::Callback {
                    parent: child_call.id,
                    function,
                    args: vec![Value::Int(2)],
                },
            ),
        )
        .unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(grandchild))] = out.as_slice() else {
        panic!("expected provider")
    };
    assert_eq!(dispatcher.dispatch_host_override(grandchild).unwrap(), None);
    assert_eq!(
        dispatcher.cancel(grandchild.sequence).unwrap(),
        vec![
            Dispatch::Send(1, frame(root_call.id, Message::Cancel)),
            Dispatch::Send(2, frame(child_call.id, Message::Cancel))
        ]
    );
    assert!(!dispatcher.cleanup_pending());
    assert!(dispatcher.vm().pending_requests().is_empty());
    assert!(dispatcher.cancel(grandchild.sequence).is_err());
}

#[test]
fn dispatcher_close_and_drop_do_not_cancel_unrelated_tasks() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, entry, exclusive, config) = waiting_callback_vm();
    let other;
    {
        let mut dispatcher = Dispatcher::new(&mut vm);
        open_dispatcher_session(&mut dispatcher, 1, config.clone());
        open_dispatcher_session(&mut dispatcher, 2, config.clone());
        let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
            panic!("expected root")
        };
        dispatcher.begin(1, &root).unwrap();
        assert_eq!(
            dispatcher.close(1).unwrap(),
            vec![
                Dispatch::Send(1, frame(0, Message::Close)),
                Dispatch::Closed(1)
            ]
        );
        assert!(dispatcher.close(1).is_err());
        assert!(dispatcher.vm().pending_requests().is_empty());
        assert_eq!(
            dispatcher.close_all(),
            vec![
                Dispatch::Send(2, frame(0, Message::Close)),
                Dispatch::Closed(2)
            ]
        );
        assert!(!dispatcher.cleanup_pending());
        assert!(dispatcher.close_all().is_empty());
        open_dispatcher_session(&mut dispatcher, 3, config);
        let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
            panic!("expected root")
        };
        dispatcher.begin(3, &root).unwrap();
        let Execution::AwaitingHost(request) = dispatcher.vm_mut().start(exclusive, &[]).unwrap()
        else {
            panic!("expected unrelated request")
        };
        other = request.sequence;
    }
    assert_eq!(vm.pending_requests(), vec![other]);
    vm.reject(other).unwrap();
}

#[cfg(not(any(feature = "without-reference", feature = "without-async")))]
fn stack_callback_vm() -> (nexa::vm::Vm, Id, Configuration) {
    use nexa::{
        binary, contracts,
        execution::{ContextMember, VStackDescriptor, Visibility},
        linker::Program,
        vm::{Limits, Vm},
        DescriptorRef, Op, State, Storage, SymbolVersion,
    };
    let registry = contracts::parse(include_str!("fixtures/host.rows")).unwrap();
    let source = r#"@use demo "demo"
state int count = 0;
fn Main() {}
export async fn Entry() int { return await demo::Double(20); }
export fn Exclusive() int { return demo::Double(1); }
async fn Worker() int { return 42; }
async fn Owner() int { return await demo::Double(20); }
fn Control() int { return 0; }
async fn JoinWorker() int { return 0; }
async fn YieldOwner() int { return 0; }
async fn SuspendOwner() int { return 0; }
export fn StartOwner() {}
export fn ResumeOwner() {}
export fn OwnerStatus() int { return 0; }
export fn WorkerStatus() int { return 0; }
export fn Read() int { return count; }
"#;
    let mut module = nexa_compiler::compiler::compile_named_for_language(
        &[nexa_compiler::compiler::formatter::format(source)
            .unwrap()
            .as_str()],
        false,
        None,
        &[],
        &registry,
        nexa::Language::PlusPlus,
    )
    .unwrap();
    let worker = Id::symbol("vstack", "WorkerStack");
    let owner = Id::symbol("vstack", "OwnerStack");
    let count = module
        .states
        .iter()
        .position(|s| s.name == "count")
        .unwrap() as u64;
    let worker_slot = module.states.len() as u64;
    let owner_slot = worker_slot + 1;
    for (descriptor, name, entry, state) in [
        (worker, "WorkerStack", "Worker", "worker"),
        (owner, "OwnerStack", "Owner", "owner"),
    ] {
        let target = module
            .functions
            .iter()
            .find(|f| f.name == entry)
            .unwrap()
            .id;
        module.execution.vstacks.push(VStackDescriptor {
            id: descriptor,
            name: name.into(),
            version: SymbolVersion::INITIAL,
            entry: target,
            members: vec![ContextMember {
                target,
                visibility: Visibility::Public,
            }],
        });
        let ty = Type::Reference(ReferenceType::VStack(DescriptorRef {
            module: None,
            name: name.into(),
            version: SymbolVersion::INITIAL,
        }));
        module.states.push(State {
            name: state.into(),
            initial: Value::zero(ty),
            storage: Storage::State,
        });
    }
    for f in &mut module.functions {
        f.code = match f.name.as_str() {
            "Control" => vec![
                Op::VStackCreate(worker),
                Op::StoreState(worker_slot),
                Op::LoadState(worker_slot),
                Op::VStackStart,
                Op::LoadState(worker_slot),
                Op::VStackSuspend,
                Op::LoadState(worker_slot),
                Op::VStackResume,
                Op::LoadState(worker_slot),
                Op::VStackCancel,
                Op::LoadState(worker_slot),
                Op::VStackStatus,
                Op::Return,
            ],
            "JoinWorker" => vec![
                Op::VStackCreate(worker),
                Op::StoreState(worker_slot),
                Op::LoadState(worker_slot),
                Op::VStackStart,
                Op::LoadState(worker_slot),
                Op::VStackJoin,
                Op::Return,
            ],
            "YieldOwner" => vec![
                Op::Const(Value::Int(1)),
                Op::StoreState(count),
                Op::VStackYield,
                Op::Const(Value::Int(2)),
                Op::StoreState(count),
                Op::LoadState(count),
                Op::Return,
            ],
            "SuspendOwner" => vec![
                Op::LoadState(owner_slot),
                Op::VStackSuspend,
                Op::Const(Value::Int(43)),
                Op::Return,
            ],
            "StartOwner" => vec![
                Op::VStackCreate(owner),
                Op::StoreState(owner_slot),
                Op::LoadState(owner_slot),
                Op::VStackStart,
                Op::Return,
            ],
            "ResumeOwner" => vec![Op::LoadState(owner_slot), Op::VStackResume, Op::Return],
            "OwnerStatus" => vec![Op::LoadState(owner_slot), Op::VStackStatus, Op::Return],
            "WorkerStatus" => vec![Op::LoadState(worker_slot), Op::VStackStatus, Op::Return],
            _ => continue,
        };
    }
    let entry = module
        .functions
        .iter()
        .find(|f| f.name == "Entry")
        .unwrap()
        .id;
    let host = registry
        .function(nexa::contracts::function_id("demo", "Double"))
        .unwrap();
    let callbacks = ["Control", "JoinWorker", "YieldOwner", "SuspendOwner"]
        .into_iter()
        .map(|name| {
            let f = module.functions.iter().find(|f| f.name == name).unwrap();
            Contract {
                id: f.id,
                name: f.name.clone(),
                asynchronous: f.asynchronous,
                signature: f.signature.clone(),
            }
        })
        .collect();
    let config = Configuration {
        functions: vec![Contract {
            id: host.id,
            name: host.name.clone(),
            asynchronous: true,
            signature: host.signature.clone(),
        }],
        callbacks,
    };
    let vm = Vm::new(
        Program::link_with_registry(&binary::encode(&module).unwrap(), &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    (vm, entry, config)
}

#[cfg(not(any(feature = "without-reference", feature = "without-async")))]
#[test]
fn dispatcher_callback_controls_other_virtual_stacks() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, entry, config) = stack_callback_vm();
    let function = config.callbacks[0].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config);
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    assert_eq!(
        dispatcher
            .receive(
                1,
                frame(
                    2,
                    Message::Callback {
                        parent: call.id,
                        function,
                        args: vec![]
                    }
                )
            )
            .unwrap(),
        vec![Dispatch::Send(
            1,
            frame(2, Message::CallbackReturn(Some(Value::Int(7))))
        )]
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("WorkerStatus", &[]).unwrap(),
        Some(Value::Int(7))
    );
    assert!(dispatcher.poll().unwrap().is_empty());
    assert_eq!(dispatcher.vm().pending_requests(), vec![root.sequence]);
    assert_eq!(
        dispatcher
            .receive(1, frame(call.id, Message::Return(Some(Value::Int(9)))))
            .unwrap(),
        vec![Dispatch::Execution(Execution::Completed(Some(Value::Int(
            9
        ))))]
    );
}

#[cfg(not(any(feature = "without-reference", feature = "without-async")))]
#[test]
fn dispatcher_callback_join_preserves_parent_and_routes_scheduler_result() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, entry, config) = stack_callback_vm();
    let function = config.callbacks[1].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config);
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    assert_eq!(
        dispatcher
            .receive(
                1,
                frame(
                    2,
                    Message::Callback {
                        parent: call.id,
                        function,
                        args: vec![]
                    }
                )
            )
            .unwrap(),
        vec![Dispatch::Execution(Execution::AwaitingStack)]
    );
    assert_eq!(dispatcher.vm().pending_requests(), vec![root.sequence]);
    assert!(dispatcher
        .vm_mut()
        .resume(root.sequence, Some(Value::Int(1)))
        .is_err());
    assert_eq!(
        dispatcher.poll().unwrap(),
        vec![Dispatch::Execution(Execution::Completed(None))]
    );
    // Generic polling must not consume the scheduled callback or publish its result as an entry.
    assert!(dispatcher
        .vm_mut()
        .poll()
        .unwrap_err()
        .contains("dispatcher"));
    assert_eq!(
        dispatcher.poll().unwrap(),
        vec![Dispatch::Send(
            1,
            frame(2, Message::CallbackReturn(Some(Value::Int(42))))
        )]
    );
    assert_eq!(dispatcher.vm().pending_requests(), vec![root.sequence]);
    assert_eq!(
        dispatcher
            .receive(1, frame(call.id, Message::Return(Some(Value::Int(9)))))
            .unwrap(),
        vec![Dispatch::Execution(Execution::Completed(Some(Value::Int(
            9
        ))))]
    );
}

#[cfg(not(any(feature = "without-reference", feature = "without-async")))]
#[test]
fn dispatcher_callback_yield_and_self_suspend_resume_original_stack() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, _, config) = stack_callback_vm();
    let yield_function = config.callbacks[2].id;
    let suspend_function = config.callbacks[3].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config);
    dispatcher.vm_mut().invoke("StartOwner", &[]).unwrap();
    let out = dispatcher.poll().unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(root))] = out.as_slice() else {
        panic!("expected owner request")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, root).unwrap() else {
        panic!("expected call")
    };
    assert_eq!(
        dispatcher
            .receive(
                1,
                frame(
                    2,
                    Message::Callback {
                        parent: call.id,
                        function: yield_function,
                        args: vec![]
                    }
                )
            )
            .unwrap(),
        vec![Dispatch::Execution(Execution::AwaitingStack)]
    );
    assert_eq!(dispatcher.vm().pending_requests(), vec![root.sequence]);
    assert_eq!(
        dispatcher.vm_mut().invoke("OwnerStatus", &[]).unwrap(),
        Some(Value::Int(1))
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("Read", &[]).unwrap(),
        Some(Value::Int(1))
    );
    assert_eq!(
        dispatcher.poll().unwrap(),
        vec![Dispatch::Send(
            1,
            frame(2, Message::CallbackReturn(Some(Value::Int(2))))
        )]
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("OwnerStatus", &[]).unwrap(),
        Some(Value::Int(4))
    );
    assert_eq!(
        dispatcher
            .receive(
                1,
                frame(
                    4,
                    Message::Callback {
                        parent: call.id,
                        function: suspend_function,
                        args: vec![]
                    }
                )
            )
            .unwrap(),
        vec![Dispatch::Execution(Execution::AwaitingStack)]
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("OwnerStatus", &[]).unwrap(),
        Some(Value::Int(3))
    );
    assert!(dispatcher.poll().unwrap().is_empty());
    dispatcher.vm_mut().invoke("ResumeOwner", &[]).unwrap();
    assert_eq!(
        dispatcher.poll().unwrap(),
        vec![Dispatch::Send(
            1,
            frame(4, Message::CallbackReturn(Some(Value::Int(43))))
        )]
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("OwnerStatus", &[]).unwrap(),
        Some(Value::Int(4))
    );
    assert_eq!(
        dispatcher
            .receive(1, frame(call.id, Message::Return(Some(Value::Int(9)))))
            .unwrap(),
        vec![Dispatch::Execution(Execution::Completed(None))]
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("OwnerStatus", &[]).unwrap(),
        Some(Value::Int(5))
    );
}

#[cfg(not(any(feature = "without-reference", feature = "without-async")))]
#[test]
fn dispatcher_cancel_parked_callbacks_preserves_committed_child_starts() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, entry, config) = stack_callback_vm();
    let join_function = config.callbacks[1].id;
    let yield_function = config.callbacks[2].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config);
    let Execution::AwaitingHost(root) = dispatcher.vm_mut().start(entry, &[]).unwrap() else {
        panic!("expected root")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, &root).unwrap() else {
        panic!("expected call")
    };
    assert_eq!(
        dispatcher
            .receive(
                1,
                frame(
                    2,
                    Message::Callback {
                        parent: call.id,
                        function: join_function,
                        args: vec![]
                    }
                )
            )
            .unwrap(),
        vec![Dispatch::Execution(Execution::AwaitingStack)]
    );
    assert_eq!(
        dispatcher.cancel(root.sequence).unwrap(),
        vec![Dispatch::Send(1, frame(call.id, Message::Cancel))]
    );
    assert!(dispatcher.vm().pending_requests().is_empty());
    assert_eq!(
        dispatcher.poll().unwrap(),
        vec![Dispatch::Execution(Execution::Completed(None))]
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("WorkerStatus", &[]).unwrap(),
        Some(Value::Int(5))
    );
    assert!(dispatcher.poll().unwrap().is_empty());
    dispatcher.vm_mut().invoke("StartOwner", &[]).unwrap();
    let out = dispatcher.poll().unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(root))] = out.as_slice() else {
        panic!("expected owner request")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, root).unwrap() else {
        panic!("expected call")
    };
    assert_eq!(
        dispatcher
            .receive(
                1,
                frame(
                    4,
                    Message::Callback {
                        parent: call.id,
                        function: yield_function,
                        args: vec![]
                    }
                )
            )
            .unwrap(),
        vec![Dispatch::Execution(Execution::AwaitingStack)]
    );
    assert_eq!(
        dispatcher.cancel(root.sequence).unwrap(),
        vec![Dispatch::Send(1, frame(call.id, Message::Cancel))]
    );
    assert!(dispatcher.vm().pending_requests().is_empty());
    assert_eq!(
        dispatcher.vm_mut().invoke("OwnerStatus", &[]).unwrap(),
        Some(Value::Int(7))
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("Read", &[]).unwrap(),
        Some(Value::Int(1))
    );
    assert!(dispatcher.poll().unwrap().is_empty());
}

#[cfg(not(any(feature = "without-reference", feature = "without-async")))]
#[test]
fn dispatcher_callback_join_on_virtual_stack_uses_existing_ready_order() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, _, config) = stack_callback_vm();
    let function = config.callbacks[1].id;
    let mut dispatcher = Dispatcher::new(&mut vm);
    open_dispatcher_session(&mut dispatcher, 1, config);
    dispatcher.vm_mut().invoke("StartOwner", &[]).unwrap();
    let out = dispatcher.poll().unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(root))] = out.as_slice() else {
        panic!("expected owner request")
    };
    let Dispatch::Send(1, call) = dispatcher.begin(1, root).unwrap() else {
        panic!("expected call")
    };
    assert_eq!(
        dispatcher
            .receive(
                1,
                frame(
                    2,
                    Message::Callback {
                        parent: call.id,
                        function,
                        args: vec![]
                    }
                )
            )
            .unwrap(),
        vec![Dispatch::Execution(Execution::AwaitingStack)]
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("OwnerStatus", &[]).unwrap(),
        Some(Value::Int(4))
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("WorkerStatus", &[]).unwrap(),
        Some(Value::Int(1))
    );
    assert_eq!(
        dispatcher.poll().unwrap(),
        vec![Dispatch::Execution(Execution::Completed(None))]
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("OwnerStatus", &[]).unwrap(),
        Some(Value::Int(1))
    );
    assert_eq!(
        dispatcher.poll().unwrap(),
        vec![Dispatch::Send(
            1,
            frame(2, Message::CallbackReturn(Some(Value::Int(42))))
        )]
    );
    assert_eq!(dispatcher.vm().pending_requests(), vec![root.sequence]);
    assert_eq!(
        dispatcher.vm_mut().invoke("OwnerStatus", &[]).unwrap(),
        Some(Value::Int(4))
    );
    assert_eq!(
        dispatcher
            .receive(1, frame(call.id, Message::Return(Some(Value::Int(9)))))
            .unwrap(),
        vec![Dispatch::Execution(Execution::Completed(None))]
    );
    assert_eq!(
        dispatcher.vm_mut().invoke("OwnerStatus", &[]).unwrap(),
        Some(Value::Int(5))
    );
}

#[cfg(not(any(feature = "without-reference", feature = "without-async")))]
#[test]
fn dispatcher_drop_cleans_parked_callback_after_unrelated_turn() {
    use nexa::{
        bridge::{Dispatch, Dispatcher},
        vm::Execution,
    };
    let (mut vm, _, config) = stack_callback_vm();
    let function = config.callbacks[2].id;
    let (root, other);
    {
        let mut dispatcher = Dispatcher::new(&mut vm);
        open_dispatcher_session(&mut dispatcher, 1, config);
        dispatcher.vm_mut().invoke("StartOwner", &[]).unwrap();
        let out = dispatcher.poll().unwrap();
        let [Dispatch::Execution(Execution::AwaitingHost(request))] = out.as_slice() else {
            panic!("expected owner request")
        };
        root = request.sequence;
        let Dispatch::Send(1, call) = dispatcher.begin(1, request).unwrap() else {
            panic!("expected call")
        };
        assert_eq!(
            dispatcher
                .receive(
                    1,
                    frame(
                        2,
                        Message::Callback {
                            parent: call.id,
                            function,
                            args: vec![]
                        }
                    )
                )
                .unwrap(),
            vec![Dispatch::Execution(Execution::AwaitingStack)]
        );
        let Execution::AwaitingHost(request) = dispatcher
            .vm_mut()
            .start(Id::symbol("function", "Exclusive"), &[])
            .unwrap()
        else {
            panic!("expected unrelated request")
        };
        other = request.sequence;
    }
    assert!(vm.pending_requests().contains(&root));
    assert!(vm.pending_requests().contains(&other));
    vm.reject(other).unwrap();
    assert!(vm.pending_requests().is_empty());
    assert_eq!(vm.invoke("OwnerStatus", &[]).unwrap(), Some(Value::Int(7)));
    assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(Value::Int(1)));
    assert!(vm.poll().unwrap().is_none());
}
