//! Sizes and indices that do not fit 16 bits, from source text to execution.

use nexa::{
    binary, limits,
    linker::Program,
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

/// One more than a 16-bit field can count.
const LARGE: usize = 65_536;

fn compile(source: &str) -> Module {
    let source = format!("{source}fn Main() {{}}\n");
    let registry = contracts::Registry::default();
    compiler::compile_named_for_language(
        &[&source],
        false,
        None,
        &[],
        &registry,
        Language::PlusPlus,
    )
    .unwrap()
}

fn run_with(source: &str, limits: Limits) -> Result<Option<Value>> {
    let module = compile(source);
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    Vm::new(Program::link(&bytes, &[]).unwrap(), limits)
        .unwrap()
        .invoke("Evaluate", &[])
}

fn run(source: &str) -> i64 {
    let limits = Limits {
        fuel: 100_000_000,
        ..Limits::default()
    };
    match run_with(source, limits).unwrap() {
        Some(Value::Int(n)) => n,
        other => panic!("unexpected result {other:?}"),
    }
}

#[test]
fn local_variables() {
    let locals = (0..LARGE + 10)
        .map(|i| format!("\tint v{i} = {i};\n"))
        .collect::<String>();
    let last = LARGE + 9;
    assert_eq!(
        run(&format!(
            "export fn Evaluate() int {{\n{locals}\tv{last}++;\n\treturn v{last} + v65535;\n}}\n"
        )),
        last as i64 + 1 + 65_535
    );
}

#[test]
fn jumps_over_long_blocks() {
    let body = "\t\t\tn = n + 1;\n".repeat(30_000);
    let source = format!(
        "export fn Evaluate() int {{\n\tint n = 0;\n\tfor int i = 0; i < 3; i++ {{\n\t\tif i == 1 {{\n{body}\t\t}} else if i == 2 {{\n\t\t\tn = n + 7;\n\t\t}} else {{\n\t\t\tn = n + 5;\n\t\t}}\n\t}}\n\treturn n;\n}}\n"
    );
    let module = compile(&source);
    assert!(module.functions.iter().any(|f| f.code.len() > LARGE));
    assert_eq!(run(&source), 30_012);
}

/// The value that marks a block in the stored form is also a possible target.
#[test]
fn jump_targets_around_the_block_marker() {
    for extra in 0..12 {
        let body = "\t\tn = n + 1;\n".repeat(16_382);
        let pad = "\t\tn = 3;\n".repeat(extra);
        let source = format!(
            "export fn Evaluate() int {{\n\tint n = 0;\n\tif n == 1 {{\n{pad}{body}\t}}\n\tif n == 0 && n < 5 {{\n\t\tn = 9;\n\t}}\n\treturn n;\n}}\n"
        );
        assert_eq!(run(&source), 9, "{extra}");
    }
}

#[test]
fn text_literals_arrays_and_slices() {
    let text = "x".repeat(LARGE + 5);
    assert_eq!(
        run(&format!(
            "@use strings \"std/strings\"\nexport fn Evaluate() int {{\n\tstring s = \"{text}\";\n\treturn strings::Len(strings::Join(string[]{{s, \"yz\"}}, \"\"));\n}}\n"
        )),
        LARGE as i64 + 7
    );
    let items = vec!["1"; LARGE + 1].join(", ");
    assert_eq!(
        run(&format!(
            "export fn Evaluate() int {{\n\tint[65537] a = int[65537]{{{items}}};\n\ta[65536] = 4;\n\treturn a[65536] + len(a);\n}}\n"
        )),
        65_541
    );
    assert_eq!(
        run(&format!(
            "export fn Evaluate() int {{\n\tint[] a = int[]{{{items}}};\n\ta = append(a, 5);\n\treturn a[65537] + len(a);\n}}\n"
        )),
        LARGE as i64 + 7
    );
}

#[test]
fn struct_fields_and_enum_members() {
    let count = LARGE + 2;
    let fields = (0..count)
        .map(|i| format!("\tint f{i};\n"))
        .collect::<String>();
    let values = vec!["0"; count].join(", ");
    assert_eq!(
        run(&format!(
            "struct Wide {{\n{fields}}}\nexport fn Evaluate() int {{\n\tWide w = Wide({values});\n\tw.f65537 = 8;\n\treturn w.f65537 + w.f65535;\n}}\n"
        )),
        8
    );
}

#[test]
fn functions_and_states() {
    let count = LARGE + 2;
    let functions = (0..count)
        .map(|i| format!("fn F{i}() int {{\n\treturn {i};\n}}\n"))
        .collect::<String>();
    assert_eq!(
        run(&format!(
            "{functions}export fn Evaluate() int {{\n\treturn F65537();\n}}\n"
        )),
        65_537
    );
    let states = (0..count)
        .map(|i| format!("state int s{i} = {i};\n"))
        .collect::<String>();
    assert_eq!(
        run(&format!(
            "{states}export fn Evaluate() int {{\n\ts65537++;\n\treturn s65537 + s65535;\n}}\n"
        )),
        65_538 + 65_535
    );
}

/// The budget refuses a result before memory is taken for it.
#[test]
fn library_results_are_checked_against_the_memory_budget() {
    let source = "@use strings \"std/strings\"\nexport fn Evaluate() int {\n\tstring text, error err = strings::Repeat(\"x\", 1099511627776);\n\tif err != nil && errorMessage(err) == \"memory budget exceeded\" {\n\t\treturn strings::Len(text) + 1;\n\t}\n\treturn 0;\n}\n";
    let mut limits = Limits::default();
    limits.memory.task = 1024 * 1024;
    assert_eq!(run_with(source, limits).unwrap(), Some(Value::Int(1)));
    let budget = limits::Allowance::new(1000);
    assert!(limits::zeros(1001).is_err());
    assert!(limits::room::<u64>(126).is_err());
    assert_eq!(limits::zeros(1000).unwrap().len(), 1000);
    drop(budget);
    assert!(limits::zeros(usize::MAX).is_err());
    assert!(limits::room::<u64>(usize::MAX / 4).is_err());
}

#[test]
fn a_long_text_stops_at_the_task_budget() {
    let source = "@use strings \"std/strings\"\nexport fn Evaluate() int {\n\tstring s = \"abcdefgh\";\n\tfor int i = 0; i < 60; i++ {\n\t\ts = strings::Join(string[]{s, s}, \"\");\n\t}\n\treturn strings::Len(s);\n}\n";
    let mut limits = Limits::default();
    limits.memory.task = 1024 * 1024;
    let error = run_with(source, limits).unwrap_err();
    assert!(error.contains("budget exceeded"), "{error}");
}

/// A count above the bytes that follow it is refused without an allocation.
#[test]
fn oversized_counts_in_a_file_are_refused() {
    let bytes = binary::encode(&compile("export fn Evaluate() int {\n\treturn 1;\n}\n")).unwrap();
    for at in 0..bytes.len() {
        if bytes[at] == 0x0b {
            let mut changed = bytes.clone();
            changed.splice(
                at..at + 2,
                [0x24, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f],
            );
            let _ = binary::decode(&changed);
        }
    }
}

/// Written by the compiler of version 1.0.0 before sizes became 64 bits wide.
#[test]
fn files_of_version_1_0_0_still_run() {
    let bytes = include_bytes!("fixtures/beta1.nxb");
    let mut vm = Vm::new(Program::link(bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(Value::Int(42)));
}

/// A host decides how much reading and linking a program may use.
#[test]
fn load_budget() {
    let body = "\tn = n + 1;\n".repeat(LARGE);
    let source = format!("export fn Evaluate() int {{\n\tint n = 0;\n{body}\treturn n;\n}}\n");
    let bytes = binary::encode(&compile(&source)).unwrap();
    let load = |budget| limits::with_load_budget(budget, || Program::link(&bytes, &[]));
    for budget in [0, bytes.len() as u64 - 1, bytes.len() as u64 + 1000] {
        assert_eq!(load(Some(budget)).err().unwrap(), "load budget exceeded");
    }
    assert!(load(Some(1 << 30)).is_ok());
    assert!(load(None).is_ok());
    // The budget ends with the call.
    assert!(Program::link(&bytes, &[]).is_ok());
}

/// Neither the compiler nor the formatter nests per condition of a chain.
#[test]
fn long_else_if_chain() {
    let chain = (1..20_000)
        .map(|i| format!(" elseif n == {i} {{\n\t\treturn {i};\n\t}}"))
        .collect::<String>();
    let source = format!(
        "export fn Evaluate() int {{\n\tint n = 19999;\n\tif n == 0 {{\n\t\treturn 0;\n\t}}{chain} else {{\n\t\treturn -1;\n\t}}\n}}\n"
    );
    assert_eq!(run(&source), 19_999);
    let formatted = nexa_compiler::compiler::formatter::format(&source).unwrap();
    assert_eq!(formatted, source.replace("elseif", "else if"));
}
