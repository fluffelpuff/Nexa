//! Faults found by stress tests of the formatter, the compiler and the VM.
use nexa::{
    contracts::Registry,
    linker::Program,
    vm::{Limits, MemoryLimits, Vm},
    Language, Module, Result, Type, Value,
};
use nexa_compiler::compiler::{self, assembly, formatter};

fn compile(source: &str) -> Result<Module> {
    compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &[],
        &Registry::default(),
        Language::PlusPlus,
    )
}

/// Formats, requires a second run to change nothing, and returns the result.
fn fmt(source: &str) -> String {
    let once = formatter::format(source).unwrap_or_else(|e| panic!("{e}\n{source}"));
    assert_eq!(formatter::format(&once).as_deref(), Ok(&*once), "{source}");
    once
}

fn evaluate(source: &str, limits: Limits) -> Result<Option<Value>> {
    let bytes = nexa::binary::encode(&compile(source)?)?;
    Vm::new(Program::link(&bytes, &[])?, limits)?.invoke("Evaluate", &[])
}

#[test]
fn text_over_several_lines_keeps_its_spaces() {
    let source = "export fn Evaluate() string {\n\treturn \"a   \n   b\";\n}\n\nfn Main() {\n}\n";
    assert_eq!(fmt(source), source);
    assert_eq!(
        evaluate(source, Limits::default()).unwrap(),
        Some(Value::text("a   \n   b").unwrap())
    );

    let view = "component Main() {\n\tviewnml {\n\t\t<text>first   \n   second</text>\n\t}\n}\n";
    assert_eq!(fmt(view), view);
}

#[test]
fn views_are_recognised_with_comments_and_any_closing_brace() {
    let text = "<text> a  b </text>";
    for source in [
        format!("component Main() {{\n\tviewnml /** c **/ {{\n\t\t{text}\n\t}}\n}}\n"),
        format!("component Main() {{\n\tviewnml {{\n\t\t{text}\n\t}} /** c **/\n}}\n"),
        format!("component Main() {{\n\tviewnml {{\n\t\t{text}}}\n}}\n"),
    ] {
        assert!(fmt(&source).contains(text), "{}", fmt(&source));
    }
}

#[test]
fn block_headers_with_literals() {
    let program = |header: &str| {
        format!("fn Main() {{\n\tint n = 0;\n\t{header}\n\t\tn = n + v;\n\t}}\n}}\n")
    };
    let expected = compile(&fmt(&program("for int i, int v = range int[]{1, 2} {"))).unwrap();
    for header in [
        "for int i, int v = range int[]{\n\t\t1,\n\t\t2\n\t} {",
        "for int i, int v = range int[]{1, 2}\n\t{",
    ] {
        let module = compile(&fmt(&program(header))).unwrap();
        assert_eq!(module.functions, expected.functions, "{header}");
    }
}

#[test]
fn formatting_never_joins_two_tokens() {
    for (written, joined) in [
        ("a ! = 1", "!="),
        ("a + +", "++"),
        ("a . . b", ".."),
        ("92 . 93", "92.93"),
        ("- -a", "--"),
    ] {
        let source = fmt(&format!("fn Main() {{\n\treturn {written};\n}}\n"));
        assert!(!source.contains(joined), "{source}");
    }
}

#[test]
fn second_run_of_the_formatter_changes_nothing() {
    // `fmt` checks this itself.
    for source in [
        "/**/**/",
        "fn Main() {\n\tif true {\n\t}\n\telse{}\n\t#ifdef A\n\t#end\n}\n",
        "fn Main() {\n\tif true {\n\t}\n\telse{ }\n}\n",
    ] {
        fmt(source);
    }
}

#[test]
fn comments_on_directive_lines() {
    for head in [
        "#define A/** c **/\n",
        "#define A /** one {\n\ttwo } \"x\n**/\n",
        "#define A /** one\n#end\n**/\n",
        "#define A\n#ifdef A /** b\n c **/\n#end /** d\n#else\n**/\n",
        "#define A /** x\n**/ const int Q = 1;\n",
    ] {
        let source = fmt(&format!("{head}\nfn Main() {{\n}}\n"));
        compile(&source).unwrap_or_else(|e| panic!("{e}\n{source}"));
    }
}

#[test]
fn byte_order_mark() {
    let source = "fn Main() {\n}\n";
    assert_eq!(fmt(&format!("\u{feff}{source}")), source);
    assembly::compile(
        &["\u{feff}fn Main() -> void {\n\tReturn;\n}\n"],
        false,
        None,
        &[],
        &Registry::default(),
        None,
    )
    .unwrap();
}

#[test]
fn generic_functions_that_never_stop_instantiating() {
    let source = fmt("fn F[T any](T a) {\n\tF[T[]](T[]{a});\n}\n\nfn Main() {\n\tF[int](1);\n}\n");
    let error = compile(&source).unwrap_err();
    assert!(error.contains("does not end"), "{error}");
}

#[test]
fn builtins_name_the_expected_argument_count() {
    for (call, message) in [
        ("len()", "len takes 1 argument, not 0"),
        ("error()", "error takes 1 argument, not 0"),
        ("append(1)", "append takes 2 arguments, not 1"),
        ("unwrapOr()", "unwrapOr takes 2 arguments, not 0"),
        ("isSome(1, 2)", "isSome takes 1 argument, not 2"),
    ] {
        let source = fmt(&format!("fn Main() {{\n\t{call};\n}}\n"));
        let error = compile(&source).unwrap_err();
        assert!(error.contains(message), "{call}: {error}");
    }
}

/// Every frame keeps an array and a value on the operand stack.
fn recursion(depth: u32) -> String {
    fmt(&format!(
        "fn Down(int n) int {{\n\tif n == 0 {{\n\t\treturn 0;\n\t}}\n\tint[] keep = int[]{{n}};\n\treturn keep[0] + Down(n - 1);\n}}\n\nexport fn Evaluate() int {{\n\treturn Down({depth});\n}}\n\nfn Main() {{\n}}\n"
    ))
}

/// Took minutes while every instruction looked at every frame.
#[test]
fn deep_recursion() {
    let limits = Limits {
        fuel: u32::MAX,
        ..Limits::default()
    };
    assert_eq!(
        evaluate(&recursion(100_000), limits).unwrap(),
        Some(Value::Int(5_000_050_000))
    );
}

/// The task budget counts the same bytes with remembered sizes of lower frames.
#[test]
fn deep_recursion_within_a_task_budget() {
    let limits = |task| Limits {
        fuel: u32::MAX,
        memory: MemoryLimits {
            task,
            ..MemoryLimits::default()
        },
    };
    let source = recursion(2000);
    assert_eq!(
        evaluate(&source, limits(16 << 20)).unwrap(),
        Some(Value::Int(2_001_000))
    );
    let error = evaluate(&source, limits(64 << 10)).unwrap_err();
    assert!(error.contains("budget"), "{error}");
}

/** Structs that each contain the one before twice, up to `levels`. */
fn doubling_structs(levels: u32) -> String {
    let mut source = String::from("struct A0 {\n\tint a;\n}\n");
    for i in 1..=levels {
        let j = i - 1;
        source += &format!("struct A{i} {{\n\tA{j} x;\n\tA{j} y;\n}}\n");
    }
    source
        + &format!(
            "export fn Evaluate() int {{\n\tA{levels} v;\n\treturn 1;\n}}\n\nfn Main() {{\n}}\n"
        )
}

/** Each level doubles the type, so a few lines used to exhaust the memory. */
#[test]
fn types_that_double_with_every_level_are_limited() {
    let limits = Limits {
        fuel: u32::MAX,
        ..Limits::default()
    };
    assert_eq!(
        evaluate(&fmt(&doubling_structs(12)), limits).unwrap(),
        Some(Value::Int(1))
    );
    let error = compile(&fmt(&doubling_structs(40))).unwrap_err();
    assert!(error.contains("type is too large"), "{error}");

    let mut ty = String::from("int");
    for _ in 0..40 {
        ty = format!("Pair[{ty}]");
    }
    let generic = fmt(&format!(
        "struct Pair[T any] {{\n\tT a;\n\tT b;\n}}\n\nfn Main() {{\n\t{ty} v;\n}}\n"
    ));
    let error = compile(&generic).unwrap_err();
    assert!(error.contains("type is too large"), "{error}");
}

/** Members of an expected type are no longer walked again, but still checked. */
#[test]
fn values_of_the_wrong_member_type_stay_rejected() {
    let ints = Type::Slice(std::sync::Arc::new(Type::Int));
    let nested = Type::Slice(std::sync::Arc::new(ints.clone()));
    let good = Value::make(ints.clone(), vec![Value::Int(1)]).unwrap();
    Value::make(nested.clone(), vec![good]).unwrap();
    assert!(Value::make(ints, vec![Value::Byte(1)]).is_err());
    assert!(Value::make(nested, vec![Value::Int(1)]).is_err());
}

/// Layouts that counted as formatted before must still do so.
#[test]
fn accepted_layouts_stay_accepted() {
    let source = "fn Main() {\n\tif true {\n\t}\n\telse /** c **/ {\n\t}\n}\n";
    assert_eq!(fmt(source), source);
    compile(source).unwrap();
}
