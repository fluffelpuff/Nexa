//! Nexa 1.0.0 Beta 1 scope: JIT/AOT hints are ignored and VMScript is rejected.
use nexa::{contracts, Language, Module, Result};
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

#[test]
fn jit_and_aot_directives_produce_ordinary_bytecode() {
    let plain = build("fn Main() {\n}\nexport fn F() int {\n\treturn 1;\n}\n").unwrap();
    let hinted = build(
        "#jit\n#aot release\nfn Main() {\n}\nexport fn F() int {\n\t#jit inline\n\treturn 1;\n}\n",
    )
    .unwrap();
    assert_eq!(
        nexa::binary::encode(&hinted).unwrap(),
        nexa::binary::encode(&plain).unwrap()
    );
}

#[test]
fn jit_and_aot_blocks_compile_as_if_the_directive_were_absent() {
    let bytes = |source: &str| {
        nexa::binary::encode(&build(source).unwrap_or_else(|e| panic!("{e}\n{source}"))).unwrap()
    };
    let plain =
        bytes("fn Main() {\n}\nexport fn F() int {\n\tint x = 1;\n\tx = x + 1;\n\treturn x;\n}\n");
    for source in [
        // Top level, inside a body, both kinds, nested.
        "#jit\n\tfn Main() {\n\t}\n\t#aot release\n\t\texport fn F() int {\n\t\t\tint x = 1;\n\t\t\tx = x + 1;\n\t\t\treturn x;\n\t\t}\n\t#end\n#end\n",
        "fn Main() {\n}\nexport fn F() int {\n\tint x = 1;\n\t#jit\n\t\tx = x + 1;\n\t#end\n\treturn x;\n}\n",
        // Single-line hints keep working next to blocks and conditionals.
        "#if true\n\t#jit\n\tfn Main() {\n\t}\n#end\n#aot\n\texport fn F() int {\n\t\t#jit\n\t\tint x = 1;\n\t\tx = x + 1;\n\t\treturn x;\n\t}\n#end\n",
        // A block inside an inactive branch consumes its own `#end`.
        "#if false\n\t#jit\n\t\tfn Gone() {\n\t\t}\n\t#end\n#end\nfn Main() {\n}\nexport fn F() int {\n\tint x = 1;\n\tx = x + 1;\n\treturn x;\n}\n",
    ] {
        assert_eq!(bytes(source), plain, "{source}");
        assert_eq!(compiler::formatter::format(source).unwrap(), source);
    }
    // The formatter indents an unformatted block like any other directive block.
    assert_eq!(
        compiler::formatter::format("#jit\nfn Main() {\n}\n#end\n").unwrap(),
        "#jit\n\tfn Main() {\n\t}\n#end\n"
    );
    assert_eq!(
        compiler::formatter::format("#if true\n#jit\nfn Main() {\n}\n#end\n").unwrap(),
        "#if true\n\t#jit\n\tfn Main() {\n\t}\n#end\n"
    );
    assert!(build("#jit\n\tfn Main() {\n\t}\n#else\n#end\n").is_err());
    assert!(build("fn Main() {\n}\n#end\n").is_err());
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
