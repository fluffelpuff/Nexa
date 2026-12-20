#![cfg(all(
    not(feature = "without-network"),
    not(feature = "without-ssh"),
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
        &[r#"@use std::ssh
fn Main() {}
export fn Read(string host, string fingerprint) byte[] {
	ssh::Connection c = ssh::Connect(host, 22, "user", "password", fingerprint);
	ssh::Channel channel = ssh::OpenChannel(c, "printf ok");
	byte[] result = ssh::Receive(channel, 2);
	bool channelClosed = ssh::CloseChannel(channel);
	bool closed = ssh::Close(c);
	return result;
}
export async fn ReadAsync(string host, string fingerprint) byte[] {
	ssh::Connection c = await ssh::Connect(host, 22, "user", "password", fingerprint);
	ssh::Channel channel = await ssh::OpenChannel(c, "printf ok");
	byte[] result = await ssh::Receive(channel, 2);
	bool channelClosed = await ssh::CloseChannel(channel);
	bool closed = await ssh::Close(c);
	return result;
}
export fn CloseParent(string host, string fingerprint) byte[] {
	ssh::Connection c = ssh::Connect(host, 22, "user", "password", fingerprint);
	ssh::Channel channel = ssh::OpenChannel(c, "printf ok");
	bool closed = ssh::Close(c);
	return ssh::Receive(channel, 2);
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
    for op in nexa::network_contract::OPERATIONS
        .into_iter()
        .filter(|op| op.is_ssh())
    {
        vm.register_network_provider(op, 3).unwrap();
    }
    vm.allow_connection("ssh://127.0.0.1:22").unwrap();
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
fn ssh_session_and_channel_wire_contracts() {
    let m = module();
    assert_ne!(
        NetOp::SshConnect.signature().result,
        NetOp::SshOpenChannel.signature().result
    );
    for (name, awaited) in [("Read", false), ("ReadAsync", true)] {
        let mut v = vm(&m);
        let id = m.functions.iter().find(|f| f.name == name).unwrap().id;
        let fingerprint = text(&"ab".repeat(32));
        let Execution::AwaitingHost(r) = v
            .start(id, &[text("127.0.0.1"), fingerprint.clone()])
            .unwrap()
        else {
            panic!("expected SSH connect")
        };
        let parent = i64::try_from(r.sequence).unwrap();
        assert_eq!(r.function, NetOp::SshConnect.id());
        assert_eq!(
            r.args,
            vec![
                Value::Bool(true),
                Value::Bool(awaited),
                Value::Int(parent),
                text("127.0.0.1"),
                Value::Int(22),
                text("user"),
                text("password"),
                fingerprint
            ]
        );
        assert!(v
            .resume(r.sequence, Some(peer(parent, "127.0.0.2")))
            .is_err());
        let Execution::AwaitingHost(r) = v
            .resume(r.sequence, Some(peer(parent, "127.0.0.1")))
            .unwrap()
        else {
            panic!("expected channel open")
        };
        let child = i64::try_from(r.sequence).unwrap();
        assert_ne!(child, parent);
        assert_eq!(r.function, NetOp::SshOpenChannel.id());
        assert_eq!(
            r.args,
            vec![
                Value::Bool(true),
                Value::Bool(awaited),
                Value::Int(child),
                Value::Int(parent),
                text("printf ok")
            ]
        );
        assert!(v
            .resume(r.sequence, Some(peer(child, "127.0.0.2")))
            .is_err());
        let Execution::AwaitingHost(r) = v
            .resume(r.sequence, Some(peer(child, "127.0.0.1")))
            .unwrap()
        else {
            panic!("expected channel read")
        };
        assert_eq!(r.function, NetOp::SshReceive.id());
        assert_eq!(
            r.args,
            vec![
                Value::Bool(true),
                Value::Bool(awaited),
                Value::Int(child),
                Value::Int(2)
            ]
        );
        assert!(v.resume(r.sequence, Some(bytes(b"too long"))).is_err());
        let result = bytes(b"ok");
        let Execution::AwaitingHost(r) = v.resume(r.sequence, Some(result.clone())).unwrap() else {
            panic!("expected channel close")
        };
        assert_eq!(r.function, NetOp::SshCloseChannel.id());
        let Execution::AwaitingHost(r) = v.resume(r.sequence, Some(Value::Bool(true))).unwrap()
        else {
            panic!("expected session close")
        };
        assert_eq!(r.function, NetOp::SshClose.id());
        assert_eq!(
            v.resume(r.sequence, Some(Value::Bool(true))).unwrap(),
            Execution::Completed(Some(result))
        );
        assert!(v.live_ssh_connections().is_empty());
    }
}
#[test]
fn ssh_revocation_and_parent_close_invalidate_channels() {
    let m = module();
    for (name, revoke) in [("ReadAsync", true), ("CloseParent", false)] {
        let mut v = vm(&m);
        let id = m.functions.iter().find(|f| f.name == name).unwrap().id;
        let Execution::AwaitingHost(r) = v
            .start(id, &[text("127.0.0.1"), text(&"ab".repeat(32))])
            .unwrap()
        else {
            panic!("expected connect")
        };
        let parent = i64::try_from(r.sequence).unwrap();
        let Execution::AwaitingHost(r) = v
            .resume(r.sequence, Some(peer(parent, "127.0.0.1")))
            .unwrap()
        else {
            panic!("expected open channel")
        };
        let child = i64::try_from(r.sequence).unwrap();
        let Execution::AwaitingHost(r) = v
            .resume(r.sequence, Some(peer(child, "127.0.0.1")))
            .unwrap()
        else {
            panic!("expected read or close")
        };
        if revoke {
            v.revoke_connection("ssh://127.0.0.1:22").unwrap();
            assert!(v.resume(r.sequence, Some(bytes(b"ok"))).is_err());
        } else {
            assert_eq!(r.function, NetOp::SshClose.id());
            assert!(v.resume(r.sequence, Some(Value::Bool(true))).is_err());
        }
        assert!(v.live_ssh_connections().is_empty());
    }
}
#[test]
fn ssh_requires_fingerprint_and_destination_grant() {
    let m = module();
    let id = m.functions.iter().find(|f| f.name == "Read").unwrap().id;
    assert!(vm(&m)
        .start(id, &[text("127.0.0.1"), text("invalid")])
        .is_err());
    assert!(vm(&m)
        .start(id, &[text("127.0.0.2"), text(&"ab".repeat(32))])
        .is_err());
}
