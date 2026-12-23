#![cfg(all(
    not(feature = "without-reference"),
    not(feature = "without-fs"),
    any(target_os = "linux", target_os = "macos", target_os = "freebsd")
))]
use nexa::{
    linker::Program,
    process_contract::ProcOp,
    vm::{Execution, Limits, Vm},
    *,
};
use std::sync::Arc;

fn text(s: &str) -> Value {
    Value::text(s).unwrap()
}
fn bytes(values: &[u8]) -> Value {
    Value::make(
        Type::Slice(Arc::new(Type::Byte)),
        values.iter().copied().map(Value::Byte).collect(),
    )
    .unwrap()
}
fn module() -> Module {
    nexa_compiler::compiler::compile_named_for_language(
        &[r#"@use process
fn Main() {}
export fn Echo(string path) byte[] {
	process::Process p = process::Start(path, string[]{"a"});
	int written = process::Write(p, byte[]{1, 2});
	return process::Read(p, 4);
}
export async fn Code(string path) int {
	process::Process p = await process::Start(path, string[]{});
	return await process::Wait(p);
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
fn vm(m: &Module, folder: &std::path::Path) -> Vm {
    let mut v = Vm::new(
        Program::link(&binary::encode(m).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap();
    v.share_native_path("/tools", folder, false, false).unwrap();
    v.set_environment(Some(
        nexa::launch::Environment::new([("NAME", "value")]).unwrap(),
    ))
    .unwrap();
    v
}
fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("nexa-process-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tool"), "#!/bin/sh\n").unwrap();
    dir
}
fn function(m: &Module, name: &str) -> Id {
    m.functions.iter().find(|f| f.name == name).unwrap().id
}

#[test]
fn requests_carry_the_real_path_and_the_environment() {
    let dir = folder("requests");
    let m = module();
    let mut v = vm(&m, &dir);
    v.register_process_provider(true);
    let Execution::AwaitingHost(start) = v
        .start(function(&m, "Echo"), &[text("/tools/tool")])
        .unwrap()
    else {
        panic!("expected a start request")
    };
    assert_eq!(start.function, ProcOp::Start.id());
    let token = start.sequence as i64;
    let real = dir.join("tool").canonicalize().unwrap();
    let environment = Value::make(
        Type::Map(Arc::new(Type::String), Arc::new(Type::String)),
        vec![text("NAME"), text("value")],
    )
    .unwrap();
    assert_eq!(
        start.args,
        vec![
            Value::Bool(false),
            Value::Int(token),
            text(real.to_str().unwrap()),
            Value::make(Type::Slice(Arc::new(Type::String)), vec![text("a")]).unwrap(),
            environment,
        ]
    );
    let Execution::AwaitingHost(write) = v.resume(start.sequence, Some(Value::Int(token))).unwrap()
    else {
        panic!("expected a write request")
    };
    assert_eq!(
        write.args,
        vec![Value::Bool(false), Value::Int(token), bytes(&[1, 2])]
    );
    // More bytes written than the program gave is a broken provider.
    assert!(v.resume(write.sequence, Some(Value::Int(3))).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn replies_are_checked() {
    let dir = folder("replies");
    let m = module();
    let mut v = vm(&m, &dir);
    v.register_process_provider(true);
    let echo = function(&m, "Echo");
    let Execution::AwaitingHost(start) = v.start(echo, &[text("/tools/tool")]).unwrap() else {
        panic!("expected a start request")
    };
    assert!(v
        .resume(start.sequence, Some(Value::Int(start.sequence as i64 + 1)))
        .is_err());
    v.reject(start.sequence).unwrap();
    let Execution::AwaitingHost(start) = v.start(echo, &[text("/tools/tool")]).unwrap() else {
        panic!("expected a start request")
    };
    let token = start.sequence as i64;
    let Execution::AwaitingHost(write) = v.resume(start.sequence, Some(Value::Int(token))).unwrap()
    else {
        panic!("expected a write request")
    };
    let Execution::AwaitingHost(read) = v.resume(write.sequence, Some(Value::Int(2))).unwrap()
    else {
        panic!("expected a read request")
    };
    assert_eq!(
        read.args,
        vec![Value::Bool(false), Value::Int(token), Value::Int(4)]
    );
    assert!(v
        .resume(read.sequence, Some(bytes(&[1, 2, 3, 4, 5])))
        .is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn async_start_gives_a_process_reference() {
    let dir = folder("async");
    let m = module();
    let mut v = vm(&m, &dir);
    v.register_process_provider(true);
    let Execution::AwaitingHost(start) = v
        .start(function(&m, "Code"), &[text("/tools/tool")])
        .unwrap()
    else {
        panic!("expected a start request")
    };
    assert_eq!(start.args[0], Value::Bool(true));
    let token = start.sequence as i64;
    assert!(v.can_resume_process(start.sequence));
    let Execution::AwaitingHost(wait) = v.resume(start.sequence, Some(Value::Int(token))).unwrap()
    else {
        panic!("expected a wait request")
    };
    assert_eq!(wait.function, ProcOp::Wait.id());
    assert!(v.live_processes().contains(&token));
    assert_eq!(
        v.resume(wait.sequence, Some(Value::Int(7))).unwrap(),
        Execution::Completed(Some(Value::Int(7)))
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn programs_must_lie_in_a_native_share() {
    let dir = folder("share");
    let m = module();
    let echo = function(&m, "Echo");
    let mut v = vm(&m, &dir);
    let error = v.start(echo, &[text("/tools/tool")]).unwrap_err();
    assert!(error.contains("cannot start programs"), "{error}");
    v.register_process_provider(true);
    let error = v.start(echo, &[text("/elsewhere/tool")]).unwrap_err();
    assert!(error.contains("not in a shared folder"), "{error}");
    std::os::unix::fs::symlink("/bin/sh", dir.join("shell")).unwrap();
    let error = v.start(echo, &[text("/tools/shell")]).unwrap_err();
    assert!(error.contains("outside the shared folder"), "{error}");
    let mut v = vm(&m, &dir);
    v.register_process_provider(true);
    v.disable_features(&["process".to_string()]).unwrap();
    let error = v.start(echo, &[text("/tools/tool")]).unwrap_err();
    assert!(error.contains("process"), "{error}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_compiler_checks_process_calls() {
    let compile = |source: &str| {
        nexa_compiler::compiler::compile_named_for_language(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
        )
    };
    let error = compile(
        "@use process\nfn Main() {}\nexport async fn Run() int {\n\tprocess::Process p = process::Start(\"/a\", string[]{});\n\treturn 0;\n}\n",
    )
    .unwrap_err();
    assert!(error.contains("await"), "{error}");
}
