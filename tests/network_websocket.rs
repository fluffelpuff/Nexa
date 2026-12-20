#![cfg(all(
    not(feature = "without-network"),
    not(feature = "without-websocket"),
    not(feature = "without-reference")
))]
use nexa::{
    linker::Program,
    network_contract::NetOp,
    vm::{Execution, Limits, Vm},
    *,
};
use std::sync::Arc;
fn text(s: &str) -> Value {
    Value::text(s).unwrap()
}
fn module() -> Module {
    nexa_compiler::compiler::compile_named_for_language(
        &[r#"@use std::websocket
fn Main() {}
export fn Read(string url) (bool, byte[]) {
	websocket::Connection c = websocket::Connect(url);
	bool isText, byte[] message = websocket::Receive(c, 2);
	bool closed = websocket::Close(c);
	return isText, message;
}
export async fn ReadAsync(string url) (bool, byte[]) {
	websocket::Connection c = await websocket::Connect(url);
	bool isText, byte[] message = await websocket::Receive(c, 2);
	bool closed = await websocket::Close(c);
	return isText, message;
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
    let mut vm = Vm::new(
        Program::link(&binary::encode(m).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap();
    for op in [
        NetOp::WebSocketConnect,
        NetOp::WebSocketReceive,
        NetOp::WebSocketClose,
    ] {
        vm.register_network_provider(op, 3).unwrap();
    }
    vm.allow_connection("ws://127.0.0.1:8080").unwrap();
    vm
}
fn peer(token: i64, address: &str) -> Value {
    Value::make(
        Type::Tuple(vec![Type::Int, Type::String].into()),
        vec![Value::Int(token), text(address)],
    )
    .unwrap()
}
fn message(is_text: bool, data: &[u8]) -> Value {
    let bytes = Value::make(
        Type::Slice(Arc::new(Type::Byte)),
        data.iter().map(|n| Value::Byte(*n)).collect(),
    )
    .unwrap();
    Value::make(
        NetOp::WebSocketReceive.wire_result().unwrap(),
        vec![Value::Bool(is_text), bytes],
    )
    .unwrap()
}
#[test]
fn websocket_reference_and_message_bound() {
    let m = module();
    for (name, awaited) in [("Read", false), ("ReadAsync", true)] {
        let mut v = vm(&m);
        let id = m.functions.iter().find(|f| f.name == name).unwrap().id;
        let url = text("ws://127.0.0.1:8080/socket");
        let Execution::AwaitingHost(r) = v.start(id, &[url.clone()]).unwrap() else {
            panic!("expected connect")
        };
        let token = i64::try_from(r.sequence).unwrap();
        assert_eq!(r.function, NetOp::WebSocketConnect.id());
        assert_eq!(
            r.args,
            vec![
                Value::Bool(true),
                Value::Bool(awaited),
                Value::Int(token),
                url
            ]
        );
        assert!(v
            .resume(r.sequence, Some(peer(token + 1, "127.0.0.1")))
            .is_err());
        assert!(v
            .resume(r.sequence, Some(peer(token, "127.0.0.2")))
            .is_err());
        assert!(v.resume(r.sequence, Some(peer(token, ""))).is_err());
        let Execution::AwaitingHost(r) = v
            .resume(r.sequence, Some(peer(token, "127.0.0.1")))
            .unwrap()
        else {
            panic!("expected receive")
        };
        assert_eq!(r.function, NetOp::WebSocketReceive.id());
        assert_eq!(
            r.args,
            vec![
                Value::Bool(true),
                Value::Bool(awaited),
                Value::Int(token),
                Value::Int(2)
            ]
        );
        assert!(v
            .resume(r.sequence, Some(message(false, &[1, 2, 3])))
            .is_err());
        assert!(v.resume(r.sequence, Some(message(true, &[255]))).is_err());
        let result = message(true, "ä".as_bytes());
        let Execution::AwaitingHost(r) = v.resume(r.sequence, Some(result.clone())).unwrap() else {
            panic!("expected close")
        };
        assert_eq!(r.function, NetOp::WebSocketClose.id());
        assert_eq!(
            v.resume(r.sequence, Some(Value::Bool(true))).unwrap(),
            Execution::Completed(Some(result))
        );
        assert!(v.live_websocket_connections().is_empty());
    }
}
#[test]
fn websocket_grants_distinguish_schemes_and_unverified_peers() {
    let m = module();
    let mut v = vm(&m);
    let id = m
        .functions
        .iter()
        .find(|f| f.name == "ReadAsync")
        .unwrap()
        .id;
    assert!(v.start(id, &[text("wss://127.0.0.1:8080/socket")]).is_err());
    let mut v = vm(&m);
    v.set_network_mode(network::NetworkMode::Full).unwrap();
    let Execution::AwaitingHost(r) = v.start(id, &[text("wss://example.test/socket")]).unwrap()
    else {
        panic!("expected connect")
    };
    let token = i64::try_from(r.sequence).unwrap();
    let Execution::AwaitingHost(r) = v.resume(r.sequence, Some(peer(token, ""))).unwrap() else {
        panic!("expected receive")
    };
    assert_eq!(v.live_websocket_connections(), vec![(token, false)]);
    v.allow_connection("wss://example.test:443").unwrap();
    v.set_network_mode(network::NetworkMode::Restricted)
        .unwrap();
    assert!(v.live_websocket_connections().is_empty());
    assert!(v.resume(r.sequence, Some(message(false, &[]))).is_err());
    assert_ne!(
        NetOp::WebSocketConnect.signature().result,
        NetOp::TcpConnect.signature().result
    );
}
#[test]
fn websocket_revocation_invalidates_live_numeric_peer() {
    let m = module();
    let mut v = vm(&m);
    let id = m
        .functions
        .iter()
        .find(|f| f.name == "ReadAsync")
        .unwrap()
        .id;
    let Execution::AwaitingHost(r) = v.start(id, &[text("ws://127.0.0.1:8080")]).unwrap() else {
        panic!("expected connect")
    };
    let token = i64::try_from(r.sequence).unwrap();
    let Execution::AwaitingHost(r) = v
        .resume(r.sequence, Some(peer(token, "127.0.0.1")))
        .unwrap()
    else {
        panic!("expected receive")
    };
    v.revoke_connection("ws://127.0.0.1:8080").unwrap();
    assert!(v.live_websocket_connections().is_empty());
    assert!(v.resume(r.sequence, Some(message(false, &[]))).is_err());
}
