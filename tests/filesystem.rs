#![cfg(not(feature = "without-fs"))]
use nexa::{
    filesystem::FsMode,
    fs_contract::FsOp,
    linker::Program,
    vm::{Execution, Limits, Vm},
    *,
};

fn text(s: &str) -> Value {
    Value::text(s).unwrap()
}
fn module() -> Module {
    nexa_compiler::compiler::compile_named_for_language(
        &[r#"@use std::fs
fn Main() {}
export fn Read(string path) string {
	return fs::ReadText(path);
}
export fn Write(string path, string content) bool {
	return fs::WriteText(path, content);
}
export fn Available() bool {
	return vm_feature_available("std/fs", "ReadFile");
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
    let b = binary::encode(m).unwrap();
    Vm::new(Program::link(&b, &[]).unwrap(), Limits::default()).unwrap()
}
#[test]
fn memory_mount_and_revocation() {
    let mut vm = vm(&module());
    assert_eq!(vm.fs_mode(), FsMode::Restricted);
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    vm.share_memory("/data", true).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("Write", &[text("/data/file"), text("Nexa")])
            .unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        vm.invoke("Read", &[text("/data/file")]).unwrap(),
        Some(text("Nexa"))
    );
    vm.unshare_filesystem("/data", false).unwrap();
    assert!(vm.invoke("Read", &[text("/data/file")]).is_err());
}
#[test]
fn read_only_and_disabled_mounts() {
    let m = module();
    let mut v = vm(&m);
    v.share_file("/config", b"test".to_vec(), false).unwrap();
    assert_eq!(
        v.invoke("Read", &[text("/config")]).unwrap(),
        Some(text("test"))
    );
    assert!(v.invoke("Write", &[text("/config"), text("bad")]).is_err());
    let mut v = vm(&m);
    v.share_memory("/data", true).unwrap();
    v.share_file("/data/config", b"test".to_vec(), false)
        .unwrap();
    assert!(v
        .invoke("Write", &[text("/data/config/child"), text("bad")])
        .is_err());
    let mut v = vm(&m);
    v.share_memory("/data", true).unwrap();
    assert!(v
        .invoke("Write", &[text("/data/../bad"), text("bad")])
        .is_err());
    let mut v = vm(&m);
    v.share_memory("/data", true).unwrap();
    v.disable_features(&["fs".into()]).unwrap();
    assert!(v.share_memory("/other", true).is_err());
    assert_eq!(
        v.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(false))
    );
}
#[test]
fn external_provider_uses_existing_host_request() {
    let m = module();
    let id = m.functions.iter().find(|f| f.name == "Read").unwrap().id;
    let mut v = vm(&m);
    v.share_external_filesystem("/host", false, false, 1, FsOp::ReadFile.bit())
        .unwrap();
    let Execution::AwaitingHost(r) = v.start(id, &[text("/host/file")]).unwrap() else {
        panic!("expected host request")
    };
    assert_eq!(r.function, FsOp::ReadText.id());
    assert_eq!(r.args, vec![text("1/file")]);
    assert_eq!(
        v.resume(r.sequence, Some(text("host data"))).unwrap(),
        Execution::Completed(Some(text("host data")))
    );
}
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn native_mount_rejects_symlink_escape() {
    let root = std::env::temp_dir().join(format!("nexa-fs-test-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(root.join("shared")).unwrap();
    std::fs::write(root.join("outside"), b"untouched").unwrap();
    std::os::unix::fs::symlink(root.join("outside"), root.join("shared/link")).unwrap();
    let mut v = vm(&module());
    v.share_native_path("/data", &root.join("shared"), true, false)
        .unwrap();
    let denied = v
        .invoke("Write", &[text("/data/link"), text("bad")])
        .is_err();
    let data = std::fs::read(root.join("outside")).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    assert!(denied);
    assert_eq!(data, b"untouched");
}
#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "freebsd",
    windows
))]
fn share_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("nexa-fs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("shared/sub")).unwrap();
    std::fs::write(root.join("outside"), b"untouched").unwrap();
    root
}
#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "freebsd",
    windows
))]
#[test]
fn native_share_stays_inside_its_folder() {
    let root = share_root("inside");
    std::fs::hard_link(root.join("outside"), root.join("shared/hard")).unwrap();
    let mut v = vm(&module());
    v.share_native_path("/data", &root.join("shared"), true, false)
        .unwrap();
    let wrote = v.invoke("Write", &[text("/data/sub/a.txt"), text("hi")]);
    let read = v.invoke("Read", &[text("/data/sub/a.txt")]);
    let host = std::fs::read_to_string(root.join("shared/sub/a.txt"));
    let parent = v.invoke("Read", &[text("/data/../outside")]).is_err();
    let hard = v
        .invoke("Write", &[text("/data/hard"), text("bad")])
        .is_err();
    let data = std::fs::read(root.join("outside")).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(wrote.unwrap(), Some(Value::Bool(true)));
    assert_eq!(read.unwrap(), Some(text("hi")));
    assert_eq!(host.unwrap(), "hi");
    assert!(parent);
    assert!(hard);
    assert_eq!(data, b"untouched");
}
#[cfg(windows)]
#[test]
fn native_share_rejects_reparse_points() {
    let root = share_root("reparse");
    std::fs::create_dir(root.join("outdir")).unwrap();
    std::fs::write(root.join("outdir/file"), b"untouched").unwrap();
    // A junction needs no special rights, unlike a symbolic link.
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(root.join("shared/junction"))
        .arg(root.join("outdir"))
        .status()
        .unwrap();
    assert!(made.success());
    let symlink =
        std::os::windows::fs::symlink_file(root.join("outside"), root.join("shared/link")).is_ok();
    let mut v = vm(&module());
    v.share_native_path("/data", &root.join("shared"), true, false)
        .unwrap();
    let junction = v
        .invoke("Write", &[text("/data/junction/file"), text("bad")])
        .is_err();
    let link = !symlink
        || v.invoke("Write", &[text("/data/link"), text("bad")])
            .is_err();
    let inner = std::fs::read(root.join("outdir/file")).unwrap();
    let outer = std::fs::read(root.join("outside")).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    assert!(junction);
    assert!(link);
    assert_eq!(inner, b"untouched");
    assert_eq!(outer, b"untouched");
}
