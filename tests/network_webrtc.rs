#![cfg(all(
    not(feature = "without-network"),
    not(feature = "without-webrtc"),
    not(feature = "without-reference")
))]
use nexa::{
    linker::Program,
    network::NetworkMode,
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
        &[r#"@use std::webrtc
fn Main() {}
export async fn Read(string answer) byte[] {
	webrtc::PeerConnection peer = await webrtc::CreatePeer();
	webrtc::DataChannel channel = await webrtc::OpenDataChannel(peer, "data");
	string offer = await webrtc::CreateOffer(peer);
	bool accepted = await webrtc::SetAnswer(peer, answer);
	byte[] result = await webrtc::Receive(channel, 2);
	bool closed = await webrtc::ClosePeer(peer);
	return result;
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
fn vm(m: &Module, full: bool) -> Vm {
    let mut vm = Vm::new(
        Program::link(&binary::encode(m).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap();
    for op in nexa::network_contract::OPERATIONS
        .into_iter()
        .filter(|op| op.is_webrtc())
    {
        vm.register_network_provider(op, 2).unwrap();
    }
    if full {
        vm.set_network_mode(NetworkMode::Full).unwrap();
    }
    vm
}
fn peer(token: i64, address: &str) -> Value {
    Value::make(
        Type::Tuple(vec![Type::Int, Type::String].into()),
        vec![Value::Int(token), text(address)],
    )
    .unwrap()
}
fn bytes(data: &[u8]) -> Value {
    Value::make(
        Type::Slice(Arc::new(Type::Byte)),
        data.iter().map(|n| Value::Byte(*n)).collect(),
    )
    .unwrap()
}
#[test]
fn webrtc_peer_channel_wire_contracts() {
    let m = module();
    let mut v = vm(&m, true);
    let id = m.functions.iter().find(|f| f.name == "Read").unwrap().id;
    assert_ne!(
        NetOp::WebRtcCreatePeer.signature().result,
        NetOp::WebRtcOpenDataChannel.signature().result
    );
    let Execution::AwaitingHost(r) = v.start(id, &[text("answer")]).unwrap() else {
        panic!("expected peer")
    };
    let parent = i64::try_from(r.sequence).unwrap();
    assert_eq!(r.function, NetOp::WebRtcCreatePeer.id());
    assert_eq!(
        r.args,
        vec![Value::Bool(false), Value::Bool(true), Value::Int(parent)]
    );
    assert!(v
        .resume(r.sequence, Some(peer(parent, "127.0.0.1")))
        .is_err());
    let Execution::AwaitingHost(r) = v.resume(r.sequence, Some(peer(parent, ""))).unwrap() else {
        panic!("expected channel")
    };
    let child = i64::try_from(r.sequence).unwrap();
    assert_ne!(child, parent);
    assert_eq!(r.function, NetOp::WebRtcOpenDataChannel.id());
    assert_eq!(
        r.args,
        vec![
            Value::Bool(false),
            Value::Bool(true),
            Value::Int(child),
            Value::Int(parent),
            text("data")
        ]
    );
    let Execution::AwaitingHost(r) = v.resume(r.sequence, Some(peer(child, ""))).unwrap() else {
        panic!("expected offer")
    };
    assert_eq!(r.function, NetOp::WebRtcCreateOffer.id());
    let Execution::AwaitingHost(r) = v.resume(r.sequence, Some(text("offer"))).unwrap() else {
        panic!("expected answer")
    };
    assert_eq!(r.function, NetOp::WebRtcSetAnswer.id());
    let Execution::AwaitingHost(r) = v.resume(r.sequence, Some(Value::Bool(true))).unwrap() else {
        panic!("expected receive")
    };
    assert_eq!(r.function, NetOp::WebRtcReceive.id());
    assert_eq!(
        r.args,
        vec![
            Value::Bool(false),
            Value::Bool(true),
            Value::Int(child),
            Value::Int(2)
        ]
    );
    assert!(v.resume(r.sequence, Some(bytes(b"too long"))).is_err());
    let result = bytes(b"ok");
    let Execution::AwaitingHost(r) = v.resume(r.sequence, Some(result.clone())).unwrap() else {
        panic!("expected close")
    };
    assert_eq!(r.function, NetOp::WebRtcClosePeer.id());
    assert_eq!(
        v.resume(r.sequence, Some(Value::Bool(true))).unwrap(),
        Execution::Completed(Some(result))
    );
    assert!(v.live_webrtc_connections().is_empty());
}
#[test]
fn webrtc_restricted_mode_and_revocation_fail_closed() {
    let m = module();
    let id = m.functions.iter().find(|f| f.name == "Read").unwrap().id;
    assert!(vm(&m, false).start(id, &[text("answer")]).is_err());
    let mut v = vm(&m, true);
    let Execution::AwaitingHost(r) = v.start(id, &[text("answer")]).unwrap() else {
        panic!("expected peer")
    };
    v.set_network_mode(NetworkMode::Restricted).unwrap();
    assert!(v
        .resume(
            r.sequence,
            Some(peer(i64::try_from(r.sequence).unwrap(), ""))
        )
        .is_err());
    assert!(v.live_webrtc_connections().is_empty());
}
