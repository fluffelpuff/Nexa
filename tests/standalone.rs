//! Standalone payload uses the existing module graph, including transitive dependencies.
use nexa::{
    binary, contracts,
    linker::Program,
    standalone,
    vm::{Limits, Vm},
    Language, Value,
};
use nexa_compiler::compiler;

fn build(src: &str, identity: Option<&str>, libs: &[(String, Vec<u8>)]) -> Vec<u8> {
    binary::nxbf::encode_module(
        &compiler::compile_named_for_language(
            &[compiler::formatter::format(src).unwrap().as_str()],
            identity.is_some(),
            identity,
            libs,
            &contracts::Registry::default(),
            Language::PlusPlus,
        )
        .unwrap(),
    )
    .unwrap()
}

#[test]
fn payload_contains_reachable_libraries_and_links_without_external_files() {
    let leaf = build("export fn Answer() int { return 42; }", Some("leaf"), &[]);
    let unused = build("export fn Answer() int { return 0; }", Some("unused"), &[]);
    let mut libs = vec![("leaf".into(), leaf), ("unused".into(), unused)];
    let middle = build(
        "@use leaf \"leaf\"\nexport fn Answer() int { return leaf::Answer(); }",
        Some("middle"),
        &libs,
    );
    libs.push(("middle".into(), middle));
    let app = build("@use middle \"middle\"\nfn Main() {}\nexport fn Evaluate() int { return middle::Answer(); }", None, &libs);
    let payload = standalone::pack(&app, &libs).unwrap();
    let (root, included) = standalone::unpack(&payload).unwrap();
    assert_eq!(root, app);
    assert_eq!(&root[..5], b"NXBF\x00");
    assert_eq!(
        included
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        vec!["leaf", "middle"]
    );
    for (name, bytes) in &included {
        assert_eq!(&bytes[..5], b"NXBF\x01");
        assert_eq!(
            bytes,
            &libs.iter().find(|(path, _)| path == name).unwrap().1
        );
    }
    let mut vm = Vm::new(Program::link(&root, &included).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
    assert!(standalone::pack(&app, &libs[1..]).is_err());
    let mut malformed = payload;
    malformed.push(0);
    assert!(standalone::unpack(&malformed).is_err());
}
