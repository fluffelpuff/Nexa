//! Program arguments and environment variables: what the host passes and what a program sees.
#![cfg(all(
    feature = "runtime",
    not(feature = "without-int"),
    not(feature = "without-string"),
    not(feature = "without-bool"),
    not(feature = "without-array")
))]
use nexa::{
    launch::Environment,
    limits,
    linker::Program,
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

fn compile(source: &str, language: Language) -> Result<Module> {
    compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        language,
    )
}

fn vm() -> Vm {
    let module = compile(include_str!("fixtures/launch.nxpp"), Language::PlusPlus).unwrap();
    Vm::new(
        Program::link(&binary::encode(&module).unwrap(), &[]).unwrap(),
        Limits::default(),
    )
    .unwrap()
}

fn text(value: &str) -> Value {
    Value::text(value).unwrap()
}

fn call(vm: &mut Vm, name: &str, args: &[&str]) -> String {
    let args = args.iter().map(|a| text(a)).collect::<Vec<_>>();
    match vm.invoke(name, &args).unwrap() {
        Some(Value::String(s)) => s.to_string(),
        other => panic!("{name}: {other:?}"),
    }
}

fn get(vm: &mut Vm, index: i64) -> String {
    match vm.invoke("Argument", &[Value::Int(index)]).unwrap() {
        Some(Value::String(s)) => s.to_string(),
        other => panic!("{other:?}"),
    }
}

fn list(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn arguments_keep_order_spaces_empty_entries_and_unicode() {
    let mut vm = vm();
    vm.set_arguments("app.nxb", &list(&["a b", "", "Grüße 🎉", "--fs-mode"]))
        .unwrap();
    assert_eq!(vm.invoke("Count", &[]).unwrap(), Some(Value::Int(5)));
    assert_eq!(
        call(&mut vm, "Arguments", &[]),
        "app.nxb|a b||Grüße 🎉|--fs-mode"
    );
    assert_eq!(get(&mut vm, 0), "app.nxb");
    assert_eq!(get(&mut vm, 2), "");
    for index in [-1, 5, i64::MIN, i64::MAX] {
        assert_eq!(get(&mut vm, index), "argument index out of range");
    }
}

#[test]
fn without_a_host_the_name_is_empty_and_no_variable_is_set() {
    let mut vm = vm();
    assert_eq!(vm.invoke("Count", &[]).unwrap(), Some(Value::Int(1)));
    assert_eq!(get(&mut vm, 0), "");
    assert_eq!(call(&mut vm, "Names", &[]), "");
    assert_eq!(
        call(&mut vm, "Get", &["PATH"]),
        "environment variable not set"
    );
}

#[test]
fn a_program_changes_only_its_own_environment() {
    let host = Environment::new([("B", "2"), ("A", "1"), ("EMPTY", "")]).unwrap();
    let (mut first, mut second) = (vm(), vm());
    first.set_environment(Some(host.clone())).unwrap();
    second.set_environment(Some(host)).unwrap();
    assert_eq!(call(&mut first, "Names", &[]), "A|B|EMPTY");
    assert_eq!(call(&mut first, "Get", &["EMPTY"]), "");
    assert_eq!(
        first.invoke("Has", &[text("EMPTY")]).unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(call(&mut first, "Set", &["NEXA_LAUNCH_TEST", "neu"]), "");
    assert_eq!(call(&mut first, "Set", &["A", "changed"]), "");
    assert_eq!(call(&mut first, "Remove", &["B"]), "");
    assert_eq!(call(&mut first, "Remove", &["B"]), "");
    assert_eq!(call(&mut first, "Names", &[]), "A|EMPTY|NEXA_LAUNCH_TEST");
    assert_eq!(call(&mut first, "Get", &["A"]), "changed");
    assert_eq!(call(&mut second, "Names", &[]), "A|B|EMPTY");
    assert_eq!(call(&mut second, "Get", &["A"]), "1");
    assert!(std::env::var_os("NEXA_LAUNCH_TEST").is_none());
}

#[test]
fn refused_changes_leave_the_environment_as_it_was() {
    let mut vm = vm();
    vm.set_environment(Some(Environment::new([("A", "1")]).unwrap()))
        .unwrap();
    for name in ["", "A=B", "A\0"] {
        assert_eq!(
            call(&mut vm, "Set", &[name, "x"]),
            "invalid environment variable name"
        );
        assert_eq!(
            call(&mut vm, "Remove", &[name]),
            "invalid environment variable name"
        );
        assert_eq!(
            call(&mut vm, "Get", &[name]),
            "invalid environment variable name"
        );
        assert_eq!(
            vm.invoke("Has", &[text(name)]).unwrap(),
            Some(Value::Bool(false))
        );
    }
    assert_eq!(
        call(&mut vm, "Set", &["A", "x\0y"]),
        "invalid environment variable value"
    );
    assert_eq!(call(&mut vm, "Get", &["A"]), "1");
    assert_eq!(call(&mut vm, "Names", &[]), "A");
}

#[test]
fn sizes_are_limited() {
    assert!(Environment::new([("A", "1"), ("A", "2")]).is_err());
    let value = "v".repeat(100_000);
    let count = limits::ENVIRONMENT_BYTES_GUARD / value.len() + 1;
    assert_eq!(
        Environment::new((0..count).map(|n| (format!("N{n}"), &value))).unwrap_err(),
        "environment size limit"
    );
    let mut environment = Environment::default();
    environment.set("A", &value).unwrap();
    for _ in 0..count * 2 {
        environment.set("A", &value).unwrap();
        environment.remove("A");
    }
    assert!(environment.get("A").is_none());

    let mut vm = vm();
    vm.set_arguments("kept", &[]).unwrap();
    assert!(vm.set_arguments("x", &vec![value.clone(); count]).is_err());
    assert_eq!(call(&mut vm, "Arguments", &[]), "kept");
}

#[test]
fn a_disabled_environment_shows_nothing_and_takes_nothing() {
    let mut vm = vm();
    vm.set_environment(None).unwrap();
    assert_eq!(call(&mut vm, "Names", &[]), "");
    assert_eq!(
        vm.invoke("Has", &[text("PATH")]).unwrap(),
        Some(Value::Bool(false))
    );
    for (name, args) in [
        ("Get", &["A"][..]),
        ("Set", &["A", "1"]),
        ("Remove", &["A"]),
    ] {
        assert_eq!(call(&mut vm, name, args), "environment disabled");
    }
}

#[test]
fn the_host_cannot_replace_what_the_program_has_read() {
    let mut vm = vm();
    vm.set_arguments("first", &[]).unwrap();
    vm.set_arguments("second", &[]).unwrap();
    assert_eq!(call(&mut vm, "Arguments", &[]), "second");
    assert!(vm.set_arguments("third", &[]).is_err());
    vm.set_environment(Some(Environment::default())).unwrap();
    call(&mut vm, "Names", &[]);
    assert!(vm.set_environment(None).is_err());
}

#[test]
fn the_process_environment_can_be_copied_and_selected() {
    let all = Environment::of_process(|_| true).unwrap();
    assert!(all.get("PATH").is_some());
    let one = Environment::of_process(|name| name.eq_ignore_ascii_case("PATH")).unwrap();
    assert_eq!(one.names().count(), 1);
    assert!(Environment::of_process(|_| false)
        .unwrap()
        .names()
        .next()
        .is_none());
}

#[test]
fn the_environment_counts_against_the_shared_memory() {
    let value = "v".repeat(65_535);
    let used = |variables: usize| {
        let mut vm = vm();
        vm.set_shared_memory_budget(Some(64 * 1024 * 1024)).unwrap();
        vm.set_environment(Some(
            Environment::new((0..variables).map(|n| (format!("N{n}"), &value))).unwrap(),
        ))
        .unwrap();
        vm.invoke("Count", &[]).unwrap();
        vm.shared_memory_used().unwrap()
    };
    assert!(used(10) >= used(0) + 10 * value.len() as u64);
}

#[test]
fn views_read_arguments_but_not_variables_and_hooks_do_not_write() {
    let app = |uses: &str, hook: &str, shown: &str| {
        compile(
            &format!(
                "#registry\n\tcomponent text(string text) {{}}\n#end\n{uses}component Main() {{\n{hook}\tviewnml {{\n\t\t<text>{{{shown}}}</text>\n\t}}\n}}\n"
            ),
            Language::Sharp,
        )
    };
    app("@use args\n", "", "args::Count()").unwrap();
    app("@use env\n", "", "env::Has(\"A\")").unwrap_err();
    app(
        "@use env\n",
        "\tstate bool found = false;\n\ton mount {\n\t\tfound = env::Has(\"A\");\n\t}\n",
        "found",
    )
    .unwrap();
    app(
        "@use env\n",
        "\tstate bool found = false;\n\ton mount {\n\t\terror e = env::Set(\"A\", \"1\");\n\t}\n",
        "found",
    )
    .unwrap_err();
}
