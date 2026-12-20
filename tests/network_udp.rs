#![cfg(all(
    not(feature = "without-network"),
    not(feature = "without-udp"),
    not(feature = "without-reference")
))]
use nexa::{
    linker::Program,
    network_contract::NetOp,
    vm::{Execution, Limits, Vm},
    *,
};
fn text(s: &str) -> Value {
    Value::text(s).unwrap()
}
fn module() -> Module {
    nexa_compiler::compiler::compile_named_for_language(
        &[r#"@use std::udp
fn Main() {}
export fn Read(string host, int port) byte[] {
	udp::Socket c = udp::Connect(host, port);
	byte[] response = udp::Receive(c, 2);
	bool closed = udp::Close(c);
	return response;
}
export async fn ReadAsync(string host, int port) byte[] {
	udp::Socket c = await udp::Connect(host, port);
	byte[] response = await udp::Receive(c, 2);
	bool closed = await udp::Close(c);
	return response;
}
"#],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap()
}
fn vm(m: &Module) -> Vm {
    let mut v = Vm::new(
        Program::link(&binary::encode(m).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap();
    for op in [NetOp::UdpConnect, NetOp::UdpReceive, NetOp::UdpClose] {
        v.register_network_provider(op, 3).unwrap();
    }
    v.allow_connection("udp://127.0.0.1:8080").unwrap();
    v
}
fn peer(token: i64, address: &str) -> Value {
    Value::make(
        Type::Tuple(vec![Type::Int, Type::String].into()),
        vec![Value::Int(token), text(address)],
    )
    .unwrap()
}
fn bytes(values: &[u8]) -> Value {
    Value::make(
        Type::Slice(std::sync::Arc::new(Type::Byte)),
        values.iter().map(|n| Value::Byte(*n)).collect(),
    )
    .unwrap()
}
#[test]
fn udp_reference_is_vm_owned_and_bounded() {
    let m = module();
    for (name, awaited) in [("Read", false), ("ReadAsync", true)] {
        let mut v = vm(&m);
        let id = m.functions.iter().find(|f| f.name == name).unwrap().id;
        let Execution::AwaitingHost(r) =
            v.start(id, &[text("127.0.0.1"), Value::Int(8080)]).unwrap()
        else {
            panic!("expected connect")
        };
        let token = i64::try_from(r.sequence).unwrap();
        assert_eq!(r.function, NetOp::UdpConnect.id());
        assert_eq!(
            r.args,
            vec![
                Value::Bool(true),
                Value::Bool(awaited),
                Value::Int(token),
                text("127.0.0.1"),
                Value::Int(8080)
            ]
        );
        assert!(v
            .resume(r.sequence, Some(peer(token + 1, "127.0.0.1")))
            .is_err());
        assert!(v
            .resume(r.sequence, Some(peer(token, "127.0.0.2")))
            .is_err());
        let Execution::AwaitingHost(r) = v
            .resume(r.sequence, Some(peer(token, "127.0.0.1")))
            .unwrap()
        else {
            panic!("expected receive")
        };
        assert_eq!(r.function, NetOp::UdpReceive.id());
        assert_eq!(
            r.args,
            vec![
                Value::Bool(true),
                Value::Bool(awaited),
                Value::Int(token),
                Value::Int(2)
            ]
        );
        assert!(v.resume(r.sequence, Some(bytes(&[1, 2, 3]))).is_err());
        let Execution::AwaitingHost(r) = v.resume(r.sequence, Some(bytes(&[1, 2]))).unwrap() else {
            panic!("expected close")
        };
        assert_eq!(r.function, NetOp::UdpClose.id());
        assert_eq!(
            v.resume(r.sequence, Some(Value::Bool(true))).unwrap(),
            Execution::Completed(Some(bytes(&[1, 2])))
        );
        assert!(v.live_udp_connections().is_empty());
    }
}
#[test]
fn revocation_invalidates_live_udp_reference() {
    let m = module();
    let mut v = vm(&m);
    let id = m
        .functions
        .iter()
        .find(|f| f.name == "ReadAsync")
        .unwrap()
        .id;
    let Execution::AwaitingHost(r) = v.start(id, &[text("127.0.0.1"), Value::Int(8080)]).unwrap()
    else {
        panic!("expected connect")
    };
    let token = i64::try_from(r.sequence).unwrap();
    let Execution::AwaitingHost(r) = v
        .resume(r.sequence, Some(peer(token, "127.0.0.1")))
        .unwrap()
    else {
        panic!("expected receive")
    };
    assert_eq!(v.live_udp_connections(), vec![(token, true)]);
    v.revoke_connection("udp://127.0.0.1:8080").unwrap();
    assert!(v.live_udp_connections().is_empty());
    assert!(v.resume(r.sequence, Some(bytes(&[]))).is_err());
}
#[test]
fn udp_cannot_use_tcp_grants_or_masquerade_as_tcp_type() {
    let mut v = vm(&module());
    v.revoke_connection("udp://127.0.0.1:8080").unwrap();
    v.allow_connection("tcp://127.0.0.1:8080").unwrap();
    let m = module();
    let id = m.functions.iter().find(|f| f.name == "Read").unwrap().id;
    assert!(v.start(id, &[text("127.0.0.1"), Value::Int(8080)]).is_err());
    assert_ne!(
        NetOp::UdpConnect.signature().result,
        NetOp::TcpConnect.signature().result
    );
    assert!(nexa_compiler::compiler::compile_named_for_language(
        &[r#"@use std::tcp
@use std::udp
fn Main() {
	udp::Socket s = udp::Connect("127.0.0.1", 8080);
	bool closed = tcp::Close(s);
}
"#],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus
    )
    .is_err());
}
