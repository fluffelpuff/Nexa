/** Compiler errors name the line, and with several sources the source, they are about. **/
use nexa::contracts::Registry;
use nexa::Language;
use nexa_compiler::compiler::{self, formatter};

/** The error of the sources of one program. **/
fn errors(sources: &[&str], language: Language) -> String {
    compiler::compile_named_for_language(sources, false, None, &[], &Registry::default(), language)
        .unwrap_err()
}

/** The error of one NX++ program. **/
fn error(source: &str) -> String {
    errors(&[source], Language::PlusPlus)
}

#[test]
fn syntax_errors_name_the_line_and_show_tokens_as_written() {
    for (source, message) in [
        (
            "export fn Main() {\n\tint a = 1\n\tint b = 2;\n}\n",
            "line 2: expected `;`, got `int`",
        ),
        (
            "export fn Main() {\n\tint a = 1;\n\tint b = a $ 2;\n}\n",
            "line 3: unexpected character '$'",
        ),
        (
            "export fn Main() {\n\tint a = 1 +;\n}\n",
            "line 2: expected expression, got `;`",
        ),
        (
            "export fn Main() {\n}\n\nimport \"a\";\n",
            "line 4: expected declaration, got `import`",
        ),
        (
            "export fn Main() {\n\tif true {\n\t} else if false {\n\t}\n}\n",
            "line 3: there is no `else if`; put the `if` inside `else { }`",
        ),
    ] {
        assert_eq!(error(source), message, "{source}");
    }
}

#[test]
fn layout_errors_name_the_line() {
    for (source, message) in [
        (
            "export fn Main() {\n\tif true {\n\t}\n",
            "line 1: unclosed source block",
        ),
        (
            "export fn Main() {\n\tint a = 1);\n}\n",
            "line 2: unbalanced source delimiter",
        ),
        (
            "export fn Main() {\n\tstring s = \"a;\n}\n",
            "line 2: unterminated comment or string",
        ),
        (
            "export fn Main() {\n}\n/** open\n",
            "line 3: unterminated comment or string",
        ),
    ] {
        assert_eq!(formatter::format(source).unwrap_err(), message, "{source}");
        assert_eq!(error(source), message, "{source}");
    }
}

#[test]
fn type_errors_name_the_line_and_write_types_as_the_author_does() {
    for (source, message) in [
        (
            "export fn Main() {\n\tint a = 1;\n\n\tstring s = a;\n}\n",
            "line 4: expected string, got int",
        ),
        (
            "export fn Main() {\n\tfor int i = 0; i < 3; i++ {\n\t\tbool b = i;\n\t}\n}\n",
            "line 3: expected bool, got int",
        ),
        (
            "export fn Main() {\n\tint a = 1;\n\tswitch a {\n\t\tcase 1:\n\t\ta = b;\n\t}\n}\n",
            "line 5: unknown variable b",
        ),
        (
            "export fn Main() {\n\tmap[string, int[]] m;\n\t?int[4] o = m;\n}\n",
            "line 3: expected ?int[4], got map[string, int[]]",
        ),
        (
            "export fn Main() {\n\tint a = F();\n}\nfn F() {\n}\n",
            "line 2: expected int, got no value",
        ),
        (
            "export fn Main() {\n}\nfn F() int {\n}\n",
            "line 3: missing return in F",
        ),
        (
            "export fn Main() {\n\tint a = F[int](1);\n}\nfn F[T any](T v) T {\n\tstring s = 5;\n\treturn v;\n}\n",
            "line 5: expected string, got int",
        ),
        (
            "struct Box[T any] {\n\tT value;\n}\nexport fn Main() {\n\tBox[string] b = Box[string](\"x\");\n\tint a = b;\n}\n",
            "line 6: expected int, got struct { string value; }",
        ),
    ] {
        assert_eq!(error(source), message, "{source}");
    }
}

#[test]
fn declaration_errors_name_the_line() {
    for (source, message) in [
        (
            "export fn Main() {\n}\n\nstruct C {\n\tMissing v;\n}\n",
            "line 4: unknown type Missing",
        ),
        (
            "export fn Main() {\n}\n\nfn F(Missing v) {\n}\n",
            "line 4: unknown type Missing",
        ),
        (
            "export fn Main() {\n}\nconst int a = \"x\";\n",
            "line 3: constant type mismatch",
        ),
        (
            "export fn Main() {\n}\nstate int a = \"x\";\n",
            "line 3: constant type mismatch",
        ),
        (
            "export fn Main() {\n}\nfn F() {\n}\nfn F() {\n}\n",
            "line 5: duplicate declaration F",
        ),
    ] {
        assert_eq!(error(source), message, "{source}");
    }
}

#[test]
fn view_errors_name_the_line_of_the_element() {
    let host = "#registry\n\tcomponent column() {\n\t\tslot content;\n\t}\n\tcomponent text(string text) {}\n#end\n";
    for (body, message) in [
        (
            "<column>\n\t\t\t<text>{missing}</text>\n\t\t</column>",
            "line 10: unknown variable missing",
        ),
        (
            "<column>\n\t\t\t<Nothing/>\n\t\t</column>",
            "line 10: unknown component Nothing",
        ),
    ] {
        let source = format!("{host}component Main() {{\n\tviewnml {{\n\t\t{body}\n\t}}\n}}\n");
        assert_eq!(errors(&[&source], Language::Sharp), message, "{source}");
    }
}

#[test]
fn several_sources_are_told_apart() {
    let first = "export fn Main() {\n\tint a = Helper();\n}\n";
    for (second, message) in [
        (
            "fn Helper() int {\n\treturn \"x\";\n}\n",
            "source 2, line 2: return type mismatch",
        ),
        (
            "fn Helper() int {\n\treturn 1 +;\n}\n",
            "source 2, line 2: expected expression, got `;`",
        ),
        (
            "fn Helper() int {\n\treturn 1;\n",
            "source 2, line 1: unclosed source block",
        ),
    ] {
        let error = errors(&[first, second], Language::PlusPlus);
        assert_eq!(error, message, "{second}");
    }
}

#[test]
fn lines_count_the_branches_that_directives_leave_out() {
    let source =
        "#if false\n\texport fn Old() {\n\t}\n#else\n\texport fn Main() {\n\t\tint a = true;\n\t}\n#end\n";
    assert_eq!(error(source), "line 6: expected int, got bool");
}

#[test]
fn assembly_errors_name_the_line() {
    let registry = Registry::default();
    let assemble = |sources: &[&str]| {
        compiler::assembly::compile(sources, false, None, &[], &registry, None).unwrap_err()
    };
    let unknown = "export fn Main() -> void {\n  Nonsense;\n  Return;\n}\n";
    assert_eq!(
        assemble(&[unknown]),
        "line 2: Main instruction 0: unsupported assembly instruction Nonsense"
    );
    let second = "fn F() -> void {\n  Return\n}\n";
    assert_eq!(
        assemble(&["export fn Main() -> void {\n  Return;\n}\n", second]),
        "source 2, line 2: expected `;`, got `}`"
    );
}

#[test]
fn source_numbers_become_paths() {
    let paths = ["a.nxpp", "dir/b.nxpp"];
    for (error, named) in [
        ("source 2, line 3: text", "dir/b.nxpp:3: text"),
        ("source 1: text", "a.nxpp: text"),
        ("source 3, line 1: text", "source 3, line 1: text"),
        ("text", "text"),
    ] {
        assert_eq!(compiler::name_sources(error, &paths), named);
    }
    assert_eq!(
        compiler::name_sources("line 7: text", &["a.nxpp"]),
        "a.nxpp:7: text"
    );
    assert_eq!(
        compiler::name_sources("line 7: text", &paths),
        "line 7: text"
    );
}
