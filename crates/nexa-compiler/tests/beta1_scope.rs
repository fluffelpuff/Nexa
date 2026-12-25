//! Nexa 1.0.0 Beta 3 scope: `#jit` blocks mark code for the JIT, `#aot` is
//! ignored and VMScript is rejected.
use nexa::{contracts, Language, Module, Op, Result};
use nexa_compiler::compiler;

fn build(source: &str) -> Result<Module> {
    compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
}

/// The functions of a module that contain `JitMark`, and whether the module's
/// JIT flag is set.
fn marked(source: &str) -> (Vec<String>, bool) {
    let module = build(source).unwrap_or_else(|e| panic!("{e}\n{source}"));
    let names = module
        .functions
        .iter()
        .filter(|f| f.code.iter().any(|op| matches!(op, Op::JitMark)))
        .map(|f| f.name.clone())
        .collect();
    (names, module.jit)
}

#[test]
fn aot_directives_produce_ordinary_bytecode() {
    let plain = build("fn Main() {\n}\nexport fn F() int {\n\treturn 1;\n}\n").unwrap();
    let hinted =
        build("#aot release\nfn Main() {\n}\nexport fn F() int {\n\t#aot\n\treturn 1;\n}\n")
            .unwrap();
    assert_eq!(
        nexa::binary::encode(&hinted).unwrap(),
        nexa::binary::encode(&plain).unwrap()
    );
    let block =
        build("fn Main() {\n}\n#aot release\n\texport fn F() int {\n\t\treturn 1;\n\t}\n#end\n")
            .unwrap();
    assert_eq!(
        nexa::binary::encode(&block).unwrap(),
        nexa::binary::encode(&plain).unwrap()
    );
}

#[test]
fn everything_between_jit_and_end_is_marked() {
    // Whole functions: each starts with `JitMark`, and the flag is set.
    let (names, flag) =
        marked("fn Main() {\n}\n#jit\n\tfn f() int {\n\t\treturn 1;\n\t}\n\texport fn G() int {\n\t\treturn f();\n\t}\n#end\n");
    assert_eq!(names, ["f", "G"]);
    assert!(flag);
    let module =
        build("fn Main() {\n}\n#jit\n\texport fn G() int {\n\t\treturn 1;\n\t}\n#end\n").unwrap();
    let g = module.functions.iter().find(|f| f.name == "G").unwrap();
    assert_eq!(g.code.first(), Some(&Op::JitMark));
    assert!(!g.code.contains(&Op::JitEnd));
    // Statements in a body: `JitMark` before them and `JitEnd` after them.
    let module = build(
        "fn Main() {\n}\nexport fn F() int {\n\tint x = 1;\n\t#jit\n\t\tx = x + 1;\n\t#end\n\treturn x;\n}\n",
    )
    .unwrap();
    let f = module.functions.iter().find(|f| f.name == "F").unwrap();
    let mark = f.code.iter().position(|op| *op == Op::JitMark).unwrap();
    let end = f.code.iter().position(|op| *op == Op::JitEnd).unwrap();
    assert!(0 < mark && mark < end, "{:?}", f.code);
    assert!(module.jit);
    // Inside a conditional and nested in another directive block.
    let (names, _) = marked("#if true\n\t#jit\n\t\tfn Main() {\n\t\t}\n\t#end\n#end\n");
    assert_eq!(names, ["Main"]);
    // A block inside a marked function adds nothing.
    let (names, _) =
        marked("#jit\n\tfn Main() {\n\t\t#jit\n\t\t\tint x = 1;\n\t\t#end\n\t}\n#end\n");
    assert_eq!(names, ["Main"]);
    // A block in an inactive branch marks nothing and sets no flag.
    let (names, flag) =
        marked("#if false\n\t#jit\n\t\tfn Gone() {\n\t\t}\n\t#end\n#end\nfn Main() {\n}\n");
    assert!(names.is_empty());
    assert!(!flag);
    // Strings may be used: the interpreter runs those steps.
    let (names, flag) = marked(
        "fn Main() {\n\tstring s = \"a\";\n\t#jit\n\t\ts = \"b\";\n\t#end\n}\n#jit\n\texport fn F(string s) string {\n\t\treturn s;\n\t}\n#end\n",
    );
    assert_eq!(names, ["Main", "F"]);
    assert!(flag);
    // Without `#jit` there is no mark and no flag.
    let (names, flag) = marked("fn Main() {\n}\nexport fn F() int {\n\treturn 1;\n}\n");
    assert!(names.is_empty());
    assert!(!flag);
}

#[test]
fn jit_blocks_that_cannot_be_translated_fail_to_compile() {
    for (source, message) in [
        // % on float64 cannot be translated.
        (
            "fn Main() {\n}\n#jit\n\texport fn F(float64 a) float64 {\n\t\treturn a % 2.0;\n\t}\n#end\n",
            "line 4: #jit code in F cannot be translated",
        ),
        (
            "fn Main() {\n\tfloat64 x = 1.5;\n\t#jit\n\t\tx = x % 2.0;\n\t#end\n}\n",
            "line 3: #jit code in Main cannot be translated",
        ),
        // Structs come later.
        (
            "struct P {\n\tint x;\n}\n\nfn Main() {\n\tP p = P{x: 1};\n\t#jit\n\t\tp.x = 2;\n\t#end\n}\n",
            "line 7: #jit code in Main cannot be translated",
        ),
        // Nothing to translate.
        (
            "fn Main() {\n}\n#jit\n\tconst int A = 1;\n#end\n",
            "line 3: the #jit block contains no function or statement to translate",
        ),
        // Only a block marks code: `#jit` without `#end` is an error.
        (
            "#jit\nfn Main() {\n}\n",
            "line 1: #jit needs a matching #end",
        ),
        (
            "fn Main() {\n}\nexport fn F() int {\n\t#jit inline\n\treturn 1;\n}\n",
            "line 4: #jit needs a matching #end",
        ),
    ] {
        let error = build(source)
            .err()
            .unwrap_or_else(|| panic!("compiled: {source}"));
        assert!(error.contains(message), "{source}\n{error}");
    }
    assert!(build("#jit\n\tfn Main() {\n\t}\n#else\n#end\n").is_err());
    assert!(build("fn Main() {\n}\n#end\n").is_err());
}

#[test]
fn the_formatter_indents_jit_blocks() {
    assert_eq!(
        compiler::formatter::format("#jit\nfn Main() {\n}\n#end\n").unwrap(),
        "#jit\n\tfn Main() {\n\t}\n#end\n"
    );
    for source in [
        "#jit\n\tfn Main() {\n\t}\n#end\n",
        "fn Main() {\n}\nexport fn F() int {\n\tint x = 1;\n\t#jit\n\t\tx = x + 1;\n\t#end\n\treturn x;\n}\n",
    ] {
        assert_eq!(compiler::formatter::format(source).unwrap(), source);
    }
}

#[cfg(not(feature = "vmscript"))]
#[test]
fn vmscript_directives_fail_to_compile() {
    for (kind, language) in [
        ("scriptrun", "python"),
        ("scriptrun", "nodejs"),
        ("scriptrun", "php"),
        ("vmrun", "java"),
    ] {
        let source =
            format!("#{kind} {language} Calc\n\t#export fn Next() int;\n#end\nfn Main() {{\n}}\n");
        let error = build(&source).unwrap_err();
        assert!(
            error.contains(nexa::foreign::VMSCRIPT_UNAVAILABLE),
            "{kind} {language}: {error}"
        );
    }
    // An inactive conditional branch is not a use of VMScript.
    build("#if false\n\t#scriptrun python Calc\n\t#end\n#end\nfn Main() {\n}\n").unwrap();
}
