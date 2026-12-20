#![cfg(all(
    not(feature = "without-network"),
    not(feature = "without-fetch"),
    not(feature = "without-dns")
))]
use nexa::{
    linker::Program,
    network::{Network, NetworkMode},
    network_contract::NetOp,
    vm::{Execution, Limits, Vm},
    *,
};
fn text(s: &str) -> Value {
    Value::text(s).unwrap()
}
fn module() -> Module {
    nexa_compiler::compiler::compile_named_for_language(
        &[r#"@use std::fetch
fn Main() {}
export fn Read(string url) string {
	return fetch::GetText(url);
}
export async fn ReadAsync(string url) string {
	return await fetch::GetText(url);
}
export fn Available() bool {
	return vm_feature_available("std/fetch", "GetText");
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
    Vm::new(
        Program::link(&binary::encode(m).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap()
}
#[test]
fn policy_requires_provider_and_grant() {
    let mut net = Network::default();
    let op = NetOp::FetchGetText;
    let args = || vec![text("https://api.example.test:443/x")];
    assert!(net.prepare(op, args(), true, false).is_err());
    net.register(op, 2).unwrap();
    assert!(net.prepare(op, args(), true, false).is_err());
    net.allow("https://*.example.test:443-444").unwrap();
    assert!(net.prepare(op, args(), false, false).is_err());
    assert_eq!(
        net.prepare(op, args(), true, false).unwrap(),
        vec![
            Value::Bool(true),
            Value::Bool(true),
            text("https://api.example.test:443/x")
        ]
    );
    for url in [
        "https://example.test/x",
        "https://badexample.test/x",
        "https://api.example.test:445/x",
        "https://api.example.test@evil.test/",
        "https://127.1/",
    ] {
        assert!(
            net.prepare(op, vec![text(url)], true, false).is_err(),
            "{url}"
        );
    }
    net.allow("http://192.0.2.0/24:8080").unwrap();
    assert!(net
        .prepare(op, vec![text("http://192.0.2.20:8080/")], true, false)
        .is_ok());
    assert!(net
        .prepare(op, vec![text("http://192.0.3.20:8080/")], true, false)
        .is_err());
    net.allow("https://[2001:db8::/32]:443").unwrap();
    assert!(net
        .prepare(op, vec![text("https://[2001:db8::1]/")], true, false)
        .is_ok());
    net.set_mode(NetworkMode::Disabled).unwrap();
    assert!(net.prepare(op, args(), true, false).is_err());
}
#[test]
fn sync_and_async_use_provider_and_existing_bytecode() {
    let m = module();
    let mut v = vm(&m);
    let sync = m.functions.iter().find(|f| f.name == "Read").unwrap().id;
    let asynchronous = m
        .functions
        .iter()
        .find(|f| f.name == "ReadAsync")
        .unwrap()
        .id;
    assert_eq!(
        v.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    v.register_network_provider(NetOp::FetchGetText, 3).unwrap();
    assert_eq!(v.invoke("Available", &[]).unwrap(), Some(Value::Bool(true)));
    v.allow_connection("https://example.test:443").unwrap();
    for (id, awaited) in [(sync, false), (asynchronous, true)] {
        let Execution::AwaitingHost(r) = v.start(id, &[text("https://example.test/")]).unwrap()
        else {
            panic!("expected provider request")
        };
        assert_eq!(r.function, NetOp::FetchGetText.id());
        assert_eq!(
            r.args,
            vec![
                Value::Bool(true),
                Value::Bool(awaited),
                text("https://example.test/")
            ]
        );
        assert_eq!(
            v.resume(r.sequence, Some(text("ok"))).unwrap(),
            Execution::Completed(Some(text("ok")))
        );
    }
}
#[test]
fn revocation_and_profile_prevent_dispatch_and_stale_reply() {
    let m = module();
    let mut v = vm(&m);
    let id = m.functions.iter().find(|f| f.name == "Read").unwrap().id;
    v.register_network_provider(NetOp::FetchGetText, 1).unwrap();
    v.allow_connection("https://example.test:443").unwrap();
    let Execution::AwaitingHost(r) = v.start(id, &[text("https://example.test/")]).unwrap() else {
        panic!("expected provider request")
    };
    v.revoke_connection("https://example.test:443").unwrap();
    assert!(v.resume(r.sequence, Some(text("stale"))).is_err());
    assert!(v.start(id, &[text("https://example.test/")]).is_err());
    v.set_network_mode(NetworkMode::Full).unwrap();
    v.disable_features(&["fetch.get.text".into()]).unwrap();
    assert_eq!(
        v.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert!(v.start(id, &[text("https://example.test/")]).is_err());
}
