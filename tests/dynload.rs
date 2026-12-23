//! Loading libraries while a program runs: `LoadLib`, `ResolveFromLib` and `#dynlib`.
#![cfg(all(
    feature = "runtime",
    not(feature = "without-int"),
    not(feature = "without-fs"),
    not(feature = "without-dynlibs")
))]
use nexa::{
    fs_contract::FsOp,
    linker::Program,
    vm::{Execution, Limits, Vm},
    *,
};
use nexa_compiler::compiler;

fn compile(source: &str, path: Option<&str>, libs: &[(String, Vec<u8>)]) -> Module {
    compiler::compile_named_for_language(
        &[source],
        path.is_some(),
        path,
        libs,
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap_or_else(|e| panic!("{e}\n{source}"))
}

fn library(path: &str, source: &str, libs: &[(String, Vec<u8>)]) -> (String, Vec<u8>) {
    (
        path.into(),
        binary::encode(&compile(source, Some(path), libs)).unwrap(),
    )
}

const MATH: &str = "state int calls = 0;\nexport fn Add(int a, int b) int {\n\tcalls++;\n\treturn a + b;\n}\nexport fn Calls() int {\n\treturn calls;\n}\nfn hidden(int a) int {\n\treturn a;\n}\n";
const TOP: &str = "@use demo::math\nexport fn Twice(int n) int {\n\treturn math::Add(n, n);\n}\n";

fn math() -> (String, Vec<u8>) {
    library("demo/math", MATH, &[])
}

fn top() -> (String, Vec<u8>) {
    library("demo/top", TOP, &[math()])
}

/// A program whose `Run(path)` loads a library, binds `ADD` and calls it.
const APP: &str = "#dynlib
\tAdd@1.0 (int, int) -> int = ADD
\tCalls () -> int = CALLS
#end

fn Main() {}

export fn Load(string path) string {
\tstring lib, error err = LoadLib(path);
\tif err != nil {
\t\treturn errorMessage(err);
\t}
\treturn lib;
}

export fn Bind(string lib) string {
\terror err = ResolveFromLib(lib, ADD);
\tif err != nil {
\t\treturn errorMessage(err);
\t}
\terr = ResolveFromLib(lib, CALLS);
\tif err != nil {
\t\treturn errorMessage(err);
\t}
\treturn \"ok\";
}

export fn Run(int a, int b) int {
\treturn ADD(a, b);
}

export fn Count() int {
\treturn CALLS();
}

export fn LoadThenFail(string path) int {
\tstring lib, error err = LoadLib(path);
\t?int nothing = none(int);
\treturn unwrap(nothing);
}
";

fn app() -> Vm {
    let bytes = binary::encode(&compile(APP, None, &[])).unwrap();
    Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap()
}

fn text(s: &str) -> Value {
    Value::text(s).unwrap()
}

fn call(vm: &mut Vm, name: &str, args: &[Value]) -> Value {
    vm.invoke(name, args)
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .unwrap_or_else(|| panic!("{name}: no result"))
}

fn load(vm: &mut Vm, path: &str) -> String {
    match call(vm, "Load", &[text(path)]) {
        Value::String(s) => s.to_string(),
        other => panic!("{other:?}"),
    }
}

fn bind(vm: &mut Vm, lib: &str) -> String {
    match call(vm, "Bind", &[text(lib)]) {
        Value::String(s) => s.to_string(),
        other => panic!("{other:?}"),
    }
}

fn run(vm: &mut Vm, a: i64, b: i64) -> Value {
    call(vm, "Run", &[Value::Int(a), Value::Int(b)])
}

#[test]
fn a_library_is_loaded_resolved_and_called() {
    let mut vm = app();
    vm.share_file("/libs/math.nxdynlb", math().1, false)
        .unwrap();
    assert!(vm.invoke("Run", &[Value::Int(1), Value::Int(2)]).is_err());
    assert_eq!(load(&mut vm, "/libs/math.nxdynlb"), "demo/math");
    assert_eq!(bind(&mut vm, "demo/math"), "ok");
    assert_eq!(run(&mut vm, 2, 3), Value::Int(5));
    assert_eq!(run(&mut vm, 4, 5), Value::Int(9));
    assert_eq!(call(&mut vm, "Count", &[]), Value::Int(2));
}

#[test]
fn loading_again_keeps_the_library_and_its_state() {
    let mut vm = app();
    vm.share_file("/libs/math.nxdynlb", math().1, false)
        .unwrap();
    vm.share_file("/other/math.nxdynlb", math().1, false)
        .unwrap();
    load(&mut vm, "/libs/math.nxdynlb");
    bind(&mut vm, "demo/math");
    run(&mut vm, 1, 1);
    assert_eq!(load(&mut vm, "/other/math.nxdynlb"), "demo/math");
    assert_eq!(bind(&mut vm, "demo/math"), "ok");
    run(&mut vm, 1, 1);
    assert_eq!(call(&mut vm, "Count", &[]), Value::Int(2));
}

#[test]
fn only_matching_public_functions_are_resolved() {
    let wrong = "#dynlib
\tAdd@1.0 (int) -> int = ONE
\tAdd@2.0 (int, int) -> int = LATER
\thidden (int) -> int = HIDDEN
\tMissing () -> int = MISSING
#end

fn Main() {}

export fn Try(string lib, int which) string {
\terror err = nil;
\tif which == 0 {
\t\terr = ResolveFromLib(lib, ONE);
\t} else if which == 1 {
\t\terr = ResolveFromLib(lib, LATER);
\t} else if which == 2 {
\t\terr = ResolveFromLib(lib, HIDDEN);
\t} else {
\t\terr = ResolveFromLib(lib, MISSING);
\t}
\tif err == nil {
\t\treturn \"resolved\";
\t}
\treturn errorMessage(err);
}

export fn Load(string path) string {
\tstring lib, error err = LoadLib(path);
\treturn lib;
}

export fn CallOne() int {
\treturn ONE(1);
}
";
    let bytes = binary::encode(&compile(wrong, None, &[])).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.share_file("/math.nxdynlb", math().1, false).unwrap();
    load(&mut vm, "/math.nxdynlb");
    let tried =
        |vm: &mut Vm, which: i64| match call(vm, "Try", &[text("demo/math"), Value::Int(which)]) {
            Value::String(s) => s.to_string(),
            other => panic!("{other:?}"),
        };
    assert_eq!(tried(&mut vm, 0), "Add of demo/math has another signature");
    assert_eq!(
        tried(&mut vm, 1),
        "library demo/math has no public function Add@2.0"
    );
    assert_eq!(
        tried(&mut vm, 2),
        "library demo/math has no public function hidden"
    );
    assert_eq!(
        tried(&mut vm, 3),
        "library demo/math has no public function Missing"
    );
    assert!(vm.invoke("CallOne", &[]).is_err());
    match call(&mut vm, "Try", &[text("demo/nothing"), Value::Int(0)]) {
        Value::String(s) => assert_eq!(&*s, "library demo/nothing is not loaded"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn dependencies_come_from_the_folder_of_the_library() {
    let mut vm = app();
    vm.share_file("/libs/top.nxdynlb", top().1, false).unwrap();
    assert!(load(&mut vm, "/libs/top.nxdynlb").starts_with("/libs/demo/math.nxdynlb: "));
    vm.share_file("/libs/demo/math.nxdynlb", math().1, false)
        .unwrap();
    assert_eq!(load(&mut vm, "/libs/top.nxdynlb"), "demo/top");
    assert_eq!(bind(&mut vm, "demo/math"), "ok");
    assert_eq!(run(&mut vm, 20, 22), Value::Int(42));
}

#[test]
fn a_library_in_another_version_is_refused() {
    let mut vm = app();
    let other = "export fn Add(int a, int b) int {\n\treturn a - b;\n}\n";
    let mut module = compile(other, Some("demo/math"), &[]);
    module.library_version = Some(LibraryVersion {
        major: 2,
        minor: 0,
        patch: 0,
    });
    vm.share_file("/a/math.nxdynlb", math().1, false).unwrap();
    vm.share_file("/b/math.nxdynlb", binary::encode(&module).unwrap(), false)
        .unwrap();
    assert_eq!(load(&mut vm, "/a/math.nxdynlb"), "demo/math");
    assert_eq!(
        load(&mut vm, "/b/math.nxdynlb"),
        "library demo/math is already loaded in another version"
    );
}

#[test]
fn programs_and_broken_files_are_no_libraries() {
    let mut vm = app();
    let program = binary::encode(&compile("fn Main() {}\n", None, &[])).unwrap();
    vm.share_file("/app.nxb", program, false).unwrap();
    vm.share_file("/junk.nxdynlb", b"NXBF junk".to_vec(), false)
        .unwrap();
    let mut cut = math().1;
    cut.truncate(cut.len() - 3);
    vm.share_file("/cut.nxdynlb", cut, false).unwrap();
    assert_eq!(load(&mut vm, "/app.nxb"), "/app.nxb is no Nexa library");
    assert!(load(&mut vm, "/junk.nxdynlb").starts_with("/junk.nxdynlb: "));
    assert_ne!(load(&mut vm, "/cut.nxdynlb"), "demo/math");
    // Nothing of the failed loads is visible; a good library still loads.
    vm.share_file("/math.nxdynlb", math().1, false).unwrap();
    assert_eq!(load(&mut vm, "/math.nxdynlb"), "demo/math");
    assert_eq!(bind(&mut vm, "demo/math"), "ok");
    assert_eq!(run(&mut vm, 1, 2), Value::Int(3));
}

#[test]
fn a_failed_load_changes_nothing() {
    let mut vm = app();
    vm.share_file("/math.nxdynlb", math().1, false).unwrap();
    load(&mut vm, "/math.nxdynlb");
    bind(&mut vm, "demo/math");
    run(&mut vm, 1, 1);
    vm.share_file("/top.nxdynlb", top().1, false).unwrap();
    // demo/top needs demo/math, which is loaded already.
    assert_eq!(load(&mut vm, "/top.nxdynlb"), "demo/top");
    let broken = library(
        "demo/broken",
        "@use demo::gone\nexport fn F() int {\n\treturn gone::G();\n}\n",
        &[library(
            "demo/gone",
            "export fn G() int {\n\treturn 1;\n}\n",
            &[],
        )],
    );
    vm.share_file("/x/broken.nxdynlb", broken.1, false).unwrap();
    assert!(load(&mut vm, "/x/broken.nxdynlb").starts_with("/x/demo/gone.nxdynlb: "));
    assert_eq!(run(&mut vm, 2, 2), Value::Int(4));
    assert_eq!(call(&mut vm, "Count", &[]), Value::Int(2));
}

#[test]
fn a_loaded_library_stays_when_the_caller_fails_later() {
    let mut vm = app();
    vm.share_file("/math.nxdynlb", math().1, false).unwrap();
    assert!(vm.invoke("LoadThenFail", &[text("/math.nxdynlb")]).is_err());
    assert_eq!(bind(&mut vm, "demo/math"), "ok");
    assert_eq!(run(&mut vm, 3, 4), Value::Int(7));
    assert_eq!(call(&mut vm, "Count", &[]), Value::Int(1));
}

#[test]
fn the_file_system_rules_apply() {
    let mut vm = app();
    assert!(load(&mut vm, "/math.nxdynlb").starts_with("/math.nxdynlb: "));
    assert!(load(&mut vm, "/libs/../math.nxdynlb").starts_with("/libs/../math.nxdynlb: "));
    vm.share_file("/math.nxdynlb", math().1, false).unwrap();
    vm.disable_features(&["fs".into()]).unwrap();
    assert!(load(&mut vm, "/math.nxdynlb").starts_with("/math.nxdynlb: "));
}

#[test]
fn disabled_dynamic_libraries_cannot_be_loaded() {
    let mut vm = app();
    vm.share_file("/math.nxdynlb", math().1, false).unwrap();
    vm.disable_features(&["dynlibs".into()]).unwrap();
    assert_eq!(
        load(&mut vm, "/math.nxdynlb"),
        "feature disabled by VM profile: dynlibs"
    );
    let disabled = compiler::compile_named_for_language(
        &[APP],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    );
    assert!(disabled.is_ok());
    let refused = compiler::compile_with_feature_profile(
        &[APP],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
        None,
        &[],
        &[],
        &["dynlibs".into()],
    );
    assert!(refused.unwrap_err().contains("dynlibs"));
}

#[test]
fn a_provider_reads_the_files_one_after_the_other() {
    let m = compile(APP, None, &[]);
    let id = m.functions.iter().find(|f| f.name == "Load").unwrap().id;
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.share_external_filesystem("/host", false, false, 7, FsOp::ReadFile.bit())
        .unwrap();
    let Execution::AwaitingHost(first) = vm.start(id, &[text("/host/top.nxdynlb")]).unwrap() else {
        panic!("expected a file request")
    };
    assert_eq!(first.function, FsOp::ReadFile.id());
    assert_eq!(first.args, vec![text("7/top.nxdynlb")]);
    let Execution::AwaitingHost(second) = vm.resume(first.sequence, Some(file(top().1))).unwrap()
    else {
        panic!("expected a second file request")
    };
    assert_eq!(second.args, vec![text("7/demo/math.nxdynlb")]);
    // Nothing is visible before the last file is there.
    assert_eq!(
        vm.resume(second.sequence, Some(file(math().1))).unwrap(),
        Execution::Completed(Some(text("demo/top")))
    );
    assert_eq!(bind(&mut vm, "demo/math"), "ok");
    assert_eq!(run(&mut vm, 1, 1), Value::Int(2));
}

#[test]
fn a_rejected_read_loads_nothing() {
    let m = compile(APP, None, &[]);
    let id = m.functions.iter().find(|f| f.name == "Load").unwrap().id;
    let bytes = binary::encode(&m).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.share_external_filesystem("/host", false, false, 7, FsOp::ReadFile.bit())
        .unwrap();
    let Execution::AwaitingHost(first) = vm.start(id, &[text("/host/top.nxdynlb")]).unwrap() else {
        panic!("expected a file request")
    };
    let Execution::AwaitingHost(second) = vm.resume(first.sequence, Some(file(top().1))).unwrap()
    else {
        panic!("expected a second file request")
    };
    vm.reject(second.sequence).unwrap();
    assert_eq!(bind(&mut vm, "demo/top"), "library demo/top is not loaded");
}

fn file(bytes: Vec<u8>) -> Value {
    Value::make(
        Type::Slice(std::sync::Arc::new(Type::Byte)),
        bytes.into_iter().map(Value::Byte).collect(),
    )
    .unwrap()
}

#[test]
fn source_rules() {
    let refused = |source: &str| {
        compiler::compile_named_for_language(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
        )
        .unwrap_err()
    };
    assert!(refused(
        "#dynlibl Add (int) -> int = ADD\n#dynlibl Sub (int) -> int = ADD\nfn Main() {}\n"
    )
    .contains("duplicate"));
    assert!(
        refused("#dynlibl Add (int) -> int = ADD\nfn Main() {\n\tint n = ADD(1, 2);\n}\n")
            .contains("argument count")
    );
    assert!(refused("#dynlibl Add (int) -> int = ADD\nfn Main() {\n\terror e = ResolveFromLib(\"x\", OTHER);\n}\n").contains("no #dynlib alias"));
    assert!(refused("@use core::dynlib\nfn Main() {}\n").contains("use"));
    assert!(
        refused("#dynlibl Add (int) -> int = ADD\nfn ADD() {}\nfn Main() {}\n").contains("ADD")
    );
}

#[test]
fn a_library_gets_no_host_function_it_was_not_given() {
    let mut vm = app();
    let host = "#registry\n\tfunction demo::Double(int) -> int\n#end\n@use demo\nexport fn Use(int n) int {\n\treturn demo::Double(n);\n}\n";
    vm.share_file("/host.nxdynlb", library("demo/host", host, &[]).1, false)
        .unwrap();
    assert!(load(&mut vm, "/host.nxdynlb").contains("host function"));
}

#[test]
fn a_library_cannot_use_one_the_program_holds() {
    let source = format!(
        "@use demo::math\n{APP}\nexport fn Direct() int {{\n\treturn math::Add(1, 1);\n}}\n"
    );
    let module = compile(&source, None, &[math()]);
    let names = ["demo/math".to_owned()].into_iter().collect();
    let bytes = nexa::static_link::link(&module, &[math()], &names).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    vm.share_file("/top.nxdynlb", top().1, false).unwrap();
    assert_eq!(
        load(&mut vm, "/top.nxdynlb"),
        "dynamic library demo/top cannot use the statically linked library demo/math"
    );
    assert_eq!(call(&mut vm, "Direct", &[]), Value::Int(2));
}

#[test]
fn the_formatter_keeps_dynlib_blocks() {
    assert_eq!(
        nexa_compiler::compiler::formatter::format(APP).unwrap(),
        APP
    );
    let line = "#dynlibl Add@1.0 (int, int) -> int = ADD\n\nfn Main() {}\n";
    assert_eq!(
        nexa_compiler::compiler::formatter::format(line).unwrap(),
        line
    );
}

#[test]
fn the_documented_example_compiles() {
    let guide = include_str!("../docs/LANGUAGE.md");
    let section = guide
        .split("## Libraries loaded while running")
        .nth(1)
        .unwrap();
    let example = section
        .split("```nexa\n")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap();
    compile(example, None, &[]);
    assert_eq!(
        nexa_compiler::compiler::formatter::format(example).unwrap(),
        example
    );
}
