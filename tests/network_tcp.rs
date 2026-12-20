#![cfg(all(
    not(feature = "without-network"),
    not(feature = "without-tcp"),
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
        &[r#"@use std::tcp
fn Main() {}
export fn Read(string host, int port) byte[] {
	tcp::Connection c = tcp::Connect(host, port);
	byte[] response = tcp::Receive(c, 2);
	bool closed = tcp::Close(c);
	return response;
}
export async fn ReadAsync(string host, int port) byte[] {
	tcp::Connection c = await tcp::Connect(host, port);
	byte[] response = await tcp::Receive(c, 2);
	bool closed = await tcp::Close(c);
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
    for op in [NetOp::TcpConnect, NetOp::TcpReceive, NetOp::TcpClose] {
        v.register_network_provider(op, 3).unwrap();
    }
    v.allow_connection("tcp://127.0.0.1:8080").unwrap();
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
fn tcp_reference_is_vm_owned_and_bounded() {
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
        assert_eq!(r.function, NetOp::TcpConnect.id());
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
        assert_eq!(r.function, NetOp::TcpReceive.id());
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
        assert_eq!(r.function, NetOp::TcpClose.id());
        assert_eq!(
            v.resume(r.sequence, Some(Value::Bool(true))).unwrap(),
            Execution::Completed(Some(bytes(&[1, 2])))
        );
        assert!(v.live_tcp_connections().is_empty());
    }
}
#[test]
fn revocation_invalidates_live_tcp_reference() {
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
    assert_eq!(v.live_tcp_connections(), vec![(token, true)]);
    v.revoke_connection("tcp://127.0.0.1:8080").unwrap();
    assert!(v.live_tcp_connections().is_empty());
    assert!(v.resume(r.sequence, Some(bytes(&[]))).is_err());
}
