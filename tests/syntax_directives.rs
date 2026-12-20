//! NX source syntax and compile-time directive regressions.
use nexa::{
    linker::Program,
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

fn build(source: &str) -> Module {
    compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap()
}
fn invoke(source: &str, name: &str) -> Value {
    let binary = binary::encode(&build(source)).unwrap();
    let mut vm = Vm::new(Program::link(&binary, &[]).unwrap(), Limits::default()).unwrap();
    vm.invoke(name, &[]).unwrap().unwrap()
}

#[test]
fn typed_syntax_and_all_loop_forms() {
    let source = r#"@use math
/** Typed locals, explicit generic calls and all loop forms. **/
struct Counter {
	int value;
}
fn Counter::Get(self) int {
	return self.value;
}
fn Identity[T](T value) T {
	return value;
}
fn Main() {}
export fn Evaluate() int {
	Counter counter = Counter(0);
	for int i = 0; i < 10; i++ {
		if i == 2 {
			continue;
		}
		counter.value = counter.value + 1;
	}
	for counter.value < 20 {
		counter.value = counter.value + 1;
	}
	for {
		counter.value = counter.value + 1;
		if counter.value == 42 {
			break;
		}
	}
	return math::Abs(Identity[int](counter.Get()));
}
"#;
    assert_eq!(invoke(source, "Evaluate"), Value::Int(42));
    let module = build(source);
    let f = module
        .functions
        .iter()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    assert_eq!(
        f.code
            .iter()
            .filter(|op| matches!(op, Op::LoopBack(_)))
            .count(),
        3
    );
}

#[test]
fn endless_loop_still_respects_vm_execution_budget() {
    let source = "fn Main() {\n\tfor {\n\t}\n}\n";
    let binary = binary::encode(&build(source)).unwrap();
    let mut vm = Vm::new(
        Program::link(&binary, &[]).unwrap(),
        Limits {
            fuel: 300_000,
            ..Limits::default()
        },
    )
    .unwrap();
    assert_eq!(
        vm.start(Id::symbol("function", "Main"), &[]).unwrap(),
        vm::Execution::Paused
    );
    assert_eq!(vm.resume_execution().unwrap(), vm::Execution::Paused);
    vm.stop_execution().unwrap();
}

#[test]
fn compile_time_selection_and_inline_assembly() {
    let source = r#"#define VERSION 100
#assert VERSION >= 100
#ifndef OMIT
	#define ENABLED
#end
#if defined(ENABLED)
	fn Main() {}
#elif defined(OTHER)
	#error "wrong branch"
#else
	#error "wrong branch"
#end
#switch VERSION
#case 100
	export fn Evaluate() int {
		#opcode
			Const int 20
			Const int 22
			Add int
			Return
		#end
	}
#default
	#error "wrong version"
#end
#undef VERSION
#assert !defined(VERSION)
"#;
    assert_eq!(invoke(source, "Evaluate"), Value::Int(42));
}

#[test]
fn registry_alias_is_local_and_emits_existing_contract_instruction() {
    let source = r#"fn Main() {}
export fn CallIt(int n) int {
	#registryl 0x0001:0x0002 Echo@1.0 (int) -> int = NSI_ECHO
	return NSI_ECHO(n);
}
"#;
    let m = build(source);
    assert!(m
        .functions
        .iter()
        .find(|f| f.name == "CallIt")
        .unwrap()
        .code
        .iter()
        .any(|op| matches!(op, Op::CallNSI(_))));
    let invalid = format!("{source}export fn Other(int n) int {{\n\treturn NSI_ECHO(n);\n}}\n");
    assert!(compiler::compile_named_for_language(
        &[&invalid],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus
    )
    .is_err());
}

#[test]
fn source_options_embed_typed_values_and_set_cli_definitions() {
    let dir = std::env::temp_dir().join(format!("nexa-embed-syntax-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("data.txt"), "Nexa").unwrap();
    std::fs::write(dir.join("bytes.dat"), [0, 42, 255]).unwrap();
    let source = r#"#assert defined(DEBUG)
#assert VERSION == 100
#embed
	string TEXT = "data.txt"
	byte[] DATA = "bytes.dat"
#end
fn Main() {}
export fn Read() string {
	return TEXT;
}
export fn Bytes() byte[] {
	return DATA;
}
"#;
    let module = compiler::compile_with_source_options(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
        None,
        None,
        &["DEBUG".into(), "VERSION=100".into()],
        &[dir.clone()],
    )
    .unwrap();
    assert_eq!(module.execution.embedded_resources.len(), 2);
    assert_eq!(module.execution.embedded_resources[0].name, "TEXT");
    assert_eq!(
        module.execution.embedded_resources[0].data.as_slice(),
        b"Nexa"
    );
    assert!(module.execution.embedded_resources[0].text);
    assert_eq!(module.execution.embedded_resources[1].data, [0, 42, 255]);
    assert!(!module.execution.embedded_resources[1].text);
    let private = compiler::compile_with_feature_profile(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
        None,
        None,
        &["DEBUG".into(), "VERSION=100".into()],
        &[dir.clone()],
        &["fs".into()],
    )
    .unwrap();
    assert_eq!(
        private.execution.embedded_resources,
        module.execution.embedded_resources
    );
    assert!(private.execution.filesystem_resources.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
    let bytes = binary::encode(&module).unwrap();
    // Run the compiler-produced resources through the real linker and VM even
    // when the file table physically follows its consumers in a different order.
    let container = binary::nxbf::decode(&bytes).unwrap();
    assert!(container.sections.contains_key(binary::nxbf::FILES));
    let mut sections: Vec<_> = container.sections.values().rev().copied().collect();
    sections.push(binary::nxbf::Section {
        name: ".custom.test",
        required: false,
        payload: b"opaque",
    });
    let reordered = binary::nxbf::encode(container.header, &sections).unwrap();
    let decoded = binary::decode(&reordered).unwrap();
    assert_eq!(
        decoded.execution.embedded_resources,
        module.execution.embedded_resources
    );
    assert_eq!(
        decoded.execution.filesystem_resources,
        module.execution.filesystem_resources
    );
    sections.retain(|section| section.name != binary::nxbf::FILES);
    let missing_files = binary::nxbf::encode(container.header, &sections).unwrap();
    assert!(Program::link(&missing_files, &[]).is_err());
    let mut vm = Vm::new_with_capabilities(
        Program::link(&reordered, &[]).unwrap(),
        Limits::default(),
        vm::HostCapabilities {
            trusted_source_metadata: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        vm.invoke("Read", &[]).unwrap(),
        Some(Value::text("Nexa").unwrap())
    );
    assert_eq!(
        vm.invoke("Bytes", &[]).unwrap(),
        Some(
            Value::make(
                Type::Slice(std::sync::Arc::new(Type::Byte)),
                vec![Value::Byte(0), Value::Byte(42), Value::Byte(255)]
            )
            .unwrap()
        )
    );
    assert_eq!(
        module.execution.source_features,
        Some(features::SOURCE_RESOURCES)
    );
    vm.disable_features(&["assembly".into()]).unwrap();
    assert_eq!(
        vm.invoke("Read", &[]).unwrap(),
        Some(Value::text("Nexa").unwrap())
    );
    vm.disable_features(&["resources".into()]).unwrap();
    assert!(vm
        .invoke("Read", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: resources"));
}

#[test]
fn formatter_refuses_unsupported_comments_instead_of_rewriting_them() {
    for (source, line) in [
        ("// note\nfn Main() {}\n", 1),
        ("fn Main() {\n\t// note\n}\n", 2),
        ("fn Main() {\n\t/* note */\n}\n", 2),
        ("fn Main() {\n\tint x = 1; // don't \"quote\n}\n", 2),
        ("fn Main() { // {\n}\n", 1),
        ("#if true // note\nfn Main() {}\n#end\n", 1),
        ("/** open\nclose **/ // note\nfn Main() {}\n", 2),
    ] {
        let error = compiler::formatter::format(source).unwrap_err();
        assert_eq!(
            error,
            format!("line {line}: Nexa comments require /** ... **/"),
            "{source}"
        );
    }
    // The same characters stay legal in strings, documentation comments and view text.
    for source in [
        "/** https://example.com /* **/\nfn Main() {\n\tstring s = \"// /*\";\n}\n",
        "component Main() {\n\tviewnml {\n\t\t<text>https://example.com /* text */</text>\n\t}\n}\n",
        "#opcode\n\t// assembly comment\n#end\n",
    ] {
        assert_eq!(compiler::formatter::format(source).unwrap(), source);
    }
    assert_eq!(
        compiler::formatter::format("fn Main() {\n\tint x = 4 / 2;\n}\n").unwrap(),
        "fn Main() {\n\tint x = 4 / 2;\n}\n"
    );
}

#[test]
fn rejects_old_syntax_and_noncanonical_layout() {
    for source in [
        "fn Main() {\n\tx := 1;\n}\n",
        "fn Main() {\n\tint x = 1\n}\n",
        "fn Main() {\n    int x = 1;\n}\n",
        "fn Main() {\n\t// old comment\n}\n",
        "fn Main() {\n\tvar x = 1;\n}\n",
        "fn Identity[T](T x) T {\n\treturn x;\n}\nfn Main() {\n\tint x = Identity(1);\n}\n",
        "#if true\n\tfn Main() {}\n",
        "#anlang c Test\n\t#export fn F() int;\n#end\nfn Main() {}\n",
    ] {
        assert!(
            compiler::compile_named_for_language(
                &[source],
                false,
                None,
                &[],
                &contracts::Registry::default(),
                Language::PlusPlus
            )
            .is_err(),
            "accepted {source}"
        );
    }
    let source = "fn Main(){\n    int x=1;\n}\n";
    let formatted = compiler::formatter::format(source).unwrap();
    assert_eq!(formatted, "fn Main() {\n\tint x = 1;\n}\n");
    build(&formatted);
}

#[test]
fn nml_and_dart_lower_to_the_same_view_model() {
    let registry = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let nml = "component Main() {\n\tstate int counter = 0;\n\tfn Increment() {\n\t\tcounter++;\n\t}\n\tviewnml {\n\t\t<Column>\n\t\t\t<Text text=\"{counter}\" />\n\t\t\t<Button text=\"Increment\" onClick=\"{Increment}\" />\n\t\t</Column>\n\t}\n}\n";
    let dart = "component Main() {\n\tstate int counter = 0;\n\tfn Increment() {\n\t\tcounter++;\n\t}\n\tviewnxdart {\n\t\tColumn(\n\t\t\tchildren: [\n\t\t\t\tText(text: \"{counter}\"),\n\t\t\t\tButton(text: \"Increment\", onClick: Increment),\n\t\t\t],\n\t\t);\n\t}\n}\n";
    let mut a = compiler::compile_with_registry(&[nml], false, &[], &registry).unwrap();
    let mut b = compiler::compile_with_registry(&[dart], false, &[], &registry).unwrap();
    assert_eq!(
        a.execution.source_features.take(),
        Some(features::SOURCE_VIEWNML)
    );
    assert_eq!(
        b.execution.source_features.take(),
        Some(features::SOURCE_VIEWNXDART)
    );
    assert_eq!(a, b);
}

#[test]
fn formatter_keeps_empty_aggregate_distinct_from_loop_block() {
    let input = "fn Main()\n{\n    for int i=range int[]{}\n    {\n    }\n}\n";
    let canonical = "fn Main() {\n\tfor int i = range int[]{} {\n\t}\n}\n";
    assert_eq!(compiler::formatter::format(input).unwrap(), canonical);
    assert!(compiler::formatter::check(input).is_err());
    assert!(compiler::formatter::check(canonical).is_ok());
}

#[test]
fn formatter_tracks_multiline_nml_tags_and_bindings() {
    let input =
        "component Main() {\nviewnml {\n<Column>\n<Text\ntext={1 < 2}\n/>\n</Column>\n}\n}\n";
    let canonical = "component Main() {\n\tviewnml {\n\t\t<Column>\n\t\t\t<Text\n\t\t\t\ttext={1 < 2}\n\t\t\t/>\n\t\t</Column>\n\t}\n}\n";
    assert_eq!(compiler::formatter::format(input).unwrap(), canonical);
    assert!(compiler::formatter::check(canonical).is_ok());
}

#[test]
fn formatter_expands_compact_blocks_and_preserves_for_headers() {
    let input = "fn Main(){for int i=0;i<2;i++{if i==0{continue;}else{break;}}}\n";
    let canonical = "fn Main() {\n\tfor int i = 0; i < 2; i++ {\n\t\tif i == 0 {\n\t\t\tcontinue;\n\t\t} else {\n\t\t\tbreak;\n\t\t}\n\t}\n}\n";
    assert_eq!(compiler::formatter::format(input).unwrap(), canonical);
    assert!(compiler::formatter::check(input).is_err());
    assert_eq!(compiler::formatter::format(canonical).unwrap(), canonical);
    build(canonical);
}

#[test]
fn formatter_keeps_aggregate_and_quoted_delimiters_intact() {
    let input = "fn Main(){int[] values=int[]{1,2};string text=\"{;}\";}\n";
    let canonical = "fn Main() {\n\tint[] values = int[]{1, 2};\n\tstring text = \"{;}\";\n}\n";
    assert_eq!(compiler::formatter::format(input).unwrap(), canonical);
    assert!(compiler::formatter::check(canonical).is_ok());
    build(canonical);
}

#[test]
fn formatter_expands_inline_nml_without_rewriting_markup_content() {
    let input = "component Main(){viewnml{<Text text=\"a  b; {literal}\"/>}}\n";
    let canonical =
        "component Main() {\n\tviewnml {\n\t\t<Text text=\"a  b; {literal}\"/>\n\t}\n}\n";
    assert_eq!(compiler::formatter::format(input).unwrap(), canonical);
    assert!(compiler::formatter::check(canonical).is_ok());
}

#[test]
fn formatter_joins_else_and_keeps_directive_indentation() {
    let input = "#if true\nfn Main() {\nif true {\n}\nelse {\n}\n}\n#end\n";
    let canonical = "#if true\n\tfn Main() {\n\t\tif true {\n\t\t} else {\n\t\t}\n\t}\n#end\n";
    assert_eq!(compiler::formatter::format(input).unwrap(), canonical);
    assert!(compiler::formatter::check(canonical).is_ok());
    build(canonical);
}

#[test]
fn compiler_profile_restricts_each_source_loop_form_independently() {
    let forms = [
        ("loop.for", "for int i = 0; i < 1; i++"),
        ("loop.conditional", "for false"),
        ("loop.unlimited", "for"),
        ("loop.range", "for int i = range int[]{}"),
    ];
    for (feature, header) in forms {
        let source = format!("fn Main() {{\n\t{header} {{\n\t}}\n}}\n");
        build(&source);
        for (disabled, _) in forms {
            let result = compiler::compile_with_feature_profile(
                &[&source],
                false,
                None,
                &[],
                &contracts::Registry::default(),
                Language::PlusPlus,
                None,
                None,
                &[],
                &[],
                &[disabled.into()],
            );
            if feature == disabled {
                assert_eq!(
                    result.unwrap_err(),
                    format!("line 2: feature disabled by compiler profile: {feature}")
                );
            } else {
                assert!(
                    result.is_ok(),
                    "{feature} with {disabled} disabled: {result:?}"
                );
            }
        }
    }
}

#[test]
fn compiler_profile_roundtrip_and_query_preserve_default_behavior() {
    let source = r#"event Changed();
fn Main() {}
export fn ForAvailable() bool {
	return vm_feature_available("loop.for");
}
export fn RangeAvailable() bool {
	return vm_feature_available("loop.range");
}
"#;
    let compile = |disabled: &[String]| {
        compiler::compile_with_feature_profile(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            disabled,
        )
    };
    let normal = binary::encode(&build(source)).unwrap();
    assert_eq!(normal, binary::encode(&compile(&[]).unwrap()).unwrap());
    let module = compile(&["loop.for".into(), "loop.for".into()]).unwrap();
    assert_eq!(
        module.execution.disabled_features,
        vec![String::from("loop.for")]
    );
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(
        vm.invoke("ForAvailable", &[]).unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(
        vm.invoke("RangeAvailable", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    assert!(compile(&["int".into()]).is_ok());
    assert!(compile(&["struct".into()]).is_ok()); // No struct is used by this source.
    assert!(compile(&["float32".into()]).is_ok()); // Known future capabilities may be excluded in advance.
    let mut invalid = module;
    invalid.execution.disabled_features.push("loop.for".into());
    assert!(binary::encode(&invalid).is_err());
}

#[test]
fn compiler_profile_checks_directives_only_in_active_source() {
    let compile = |source: &str, feature: &str| {
        compiler::compile_with_feature_profile(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &[feature.into()],
        )
    };
    let assembly = "fn Main() {\n\t#opcodel Return\n}\n";
    assert!(compile(assembly, "assembly")
        .unwrap_err()
        .contains("feature disabled by compiler profile: assembly"));
    let inactive =
        "#if false\n\t#embedl string TEXT = \"deliberately_missing.txt\"\n#end\nfn Main() {}\n";
    assert!(compile(inactive, "resources").is_ok());
    let active = "#embedl string TEXT = \"deliberately_missing.txt\"\nfn Main() {}\n";
    assert!(compile(active, "resources")
        .unwrap_err()
        .contains("feature disabled by compiler profile: resources"));
}

#[test]
fn compiler_profile_restricts_ui_source_features() {
    let registry = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let nml = "component Main() {\n\tviewnml {\n\t\t<Text text=\"Nexa\" />\n\t}\n}\n";
    let dart = "component Main() {\n\tviewnxdart {\n\t\tText(text: \"Nexa\");\n\t}\n}\n";
    let compile = |source: &str, disabled: &[String]| {
        compiler::compile_with_feature_profile(
            &[source],
            false,
            None,
            &[],
            &registry,
            Language::Sharp,
            None,
            None,
            &[],
            &[],
            disabled,
        )
    };
    for (source, dialect, other) in [
        (nml, "viewnml", "viewnxdart"),
        (dart, "viewnxdart", "viewnml"),
    ] {
        assert!(compile(source, &[]).is_ok());
        assert!(compile(source, &[other.into()]).is_ok());
        for feature in [dialect, "nxsharp", "components"] {
            // Each is rejected where it is written, so the lines differ.
            let error = compile(source, &[feature.into()]).unwrap_err();
            let message = format!("feature disabled by compiler profile: {feature}");
            assert!(error.ends_with(&message), "{error}");
        }
    }
}

#[test]
fn compiler_profile_restricts_datatypes_in_declarations() {
    let cases = [
        ("int", "int"),
        ("byte", "byte"),
        ("float64", "float64"),
        ("bool", "bool"),
        ("string", "string"),
        ("error", "error"),
        ("array", "int[2]"),
        ("slice", "int[]"),
        ("map", "map[string, int]"),
        ("tuple", "(int, string)"),
        ("optional", "?int"),
        ("int", "map[string, int[]]"),
    ];
    for (feature, ty) in cases {
        let source = format!("fn Main() {{}}\nfn Accept({ty} value) {{}}\n");
        build(&source);
        let result = compiler::compile_with_feature_profile(
            &[&source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &[feature.into()],
        );
        assert_eq!(
            result.unwrap_err(),
            format!("line 2: feature disabled by compiler profile: {feature}")
        );
    }
}

#[test]
fn compiler_profile_restricts_unused_declarations_and_constant_values() {
    let compile = |source: &str, feature: &str| {
        compiler::compile_with_feature_profile(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &[feature.into()],
        )
    };
    let field = "struct Counter {\n\tint value;\n}\nfn Main() {}\n";
    let constant = "const bool Same = 1 == 1;\nfn Main() {}\n";
    for source in [field, constant] {
        build(source);
        assert!(compile(source, "int")
            .unwrap_err()
            .contains("feature disabled by compiler profile: int"));
    }
    let byte = "const byte Value = 1;\nfn Main() {}\n";
    build(byte);
    assert!(compile(byte, "int").is_ok());
    let inactive = "#if false\n\tconst int Value = 1;\n#end\nfn Main() {}\n";
    assert!(compile(inactive, "int").is_ok());
}

#[test]
fn compiler_profile_datatypes_apply_to_actual_bytecode() {
    let mut module = build("fn Main() {}\n");
    let main = module
        .functions
        .iter()
        .position(|f| f.name == "Main")
        .unwrap();
    module.functions[main].code = vec![
        Op::Const(Value::Int(1)),
        Op::Const(Value::Int(1)),
        Op::Eq(Type::Int),
        Op::Pop,
        Op::Return,
    ];
    let original = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&original).unwrap(), module);
    for ty in ["int", "bool"] {
        module.execution.disabled_features = vec![ty.into()];
        assert!(verifier::verify(&module)
            .unwrap_err()
            .contains(&format!("feature disabled by compiler profile: {ty}")));
        assert!(binary::encode(&module).is_err());
    }
    let assembly = "fn Main() {\n\t#opcode\n\t\tConst int 1\n\t\tPop\n\t\tReturn\n\t#end\n}\n";
    build(assembly);
    assert!(compiler::compile_with_feature_profile(
        &[assembly],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
        None,
        None,
        &[],
        &[],
        &["int".into()]
    )
    .is_err());
}

#[test]
fn datatype_profile_queries_respect_function_signatures() {
    let source = r#"fn Main() {}
export fn Integer() bool {
	return vm_feature_available(int);
}
export fn ConvertInt() bool {
	return vm_feature_available("std/convert", "IntToString");
}
export fn ConvertBool() bool {
	return vm_feature_available("std/convert", "BoolToString");
}
export fn ConvertModule() bool {
	return vm_feature_available("std/convert");
}
"#;
    let module = compiler::compile_with_feature_profile(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
        None,
        None,
        &[],
        &[],
        &["int".into()],
    )
    .unwrap();
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    for name in ["Integer", "ConvertInt"] {
        assert_eq!(vm.invoke(name, &[]).unwrap(), Some(Value::Bool(false)));
    }
    for name in ["ConvertBool", "ConvertModule"] {
        assert_eq!(vm.invoke(name, &[]).unwrap(), Some(Value::Bool(true)));
    }
}

#[test]
fn compiler_profile_restricts_additional_source_capabilities() {
    let cases = [
        ("struct", "struct Counter {\n\tint value;\n}\nfn Main() {}\n"),
        ("interfaces", "interface Reader {\n\tRead() int;\n}\nstruct Counter {\n\tint value;\n}\nfn Counter::Read(self) int {\n\treturn self.value;\n}\nfn Main() {}\n"),
        ("generics", "fn Identity[T](T value) T {\n\treturn value;\n}\nfn Main() {}\n"),
        ("methods", "struct Counter {\n\tint value;\n}\nfn Counter::Get(self) int {\n\treturn self.value;\n}\nfn Main() {}\n"),
        ("events", "event Ready();\nfn Main() {}\n"),
        ("events.struct", "struct Counter {\n\tint value;\n\tevent Ready();\n}\nfn Main() {}\n"),
        ("async", "async fn Work() {}\nfn Main() {}\n"),
        ("await", "async fn Work() int {\n\treturn 1;\n}\nasync fn Read() int {\n\treturn await Work();\n}\nfn Main() {}\n"),
        ("nsi", "#registry\n\t0x0001:0x0002 Connect@1.0 (string) -> int = NSI_CONNECT\n#end\nfn Main() {\n\tint result = NSI_CONNECT(\"address\");\n}\n"),
    ];
    for (feature, source) in cases {
        build(source);
        let disabled = [feature.into()];
        let result = compiler::compile_with_feature_profile(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &disabled,
        );
        assert!(
            result
                .unwrap_err()
                .contains(&format!("feature disabled by compiler profile: {feature}")),
            "{feature}"
        );
    }
}

#[test]
fn compiler_profile_keeps_distinct_event_and_async_capabilities_independent() {
    let compile = |source: &str, feature: &str| {
        compiler::compile_with_feature_profile(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &[feature.into()],
        )
    };
    assert!(compile(
        "struct Counter {\n\tint value;\n\tevent Ready();\n}\nfn Main() {}\n",
        "events"
    )
    .is_ok());
    assert!(compile("event Ready();\nfn Main() {}\n", "events.struct").is_ok());
    assert!(compile("async fn Work() {}\nfn Main() {}\n", "await").is_ok());
    assert!(compile(
        "struct Counter {\n\tint value;\n}\nfn Main() {}\n",
        "interfaces"
    )
    .is_ok());
    assert!(compile(
        "struct Counter {\n\tint value;\n}\nfn Main() {}\n",
        "generics"
    )
    .is_ok());
    assert!(compile(
        "struct Counter {\n\tint value;\n}\nfn Main() {}\n",
        "methods"
    )
    .is_ok());
    assert!(compile(
        "#if false\n\tstruct Counter {\n\t\tint value;\n\t}\n#end\nfn Main() {}\n",
        "struct"
    )
    .is_ok());
    let library = "export fn Read() int {\n\treturn 1;\n}\n";
    assert!(compiler::compile_with_feature_profile(
        &[library],
        true,
        Some("demo/feature"),
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
        None,
        None,
        &[],
        &[],
        &["dynlibs".into()]
    )
    .is_err());
}

#[test]
fn compiler_profile_checks_bytecode_and_keeps_symbolic_queries_usable() {
    let mut event = build("event Ready();\nfn Main() {\n\temit Ready();\n}\n");
    event.execution.disabled_features = vec!["events".into()];
    assert!(verifier::verify(&event)
        .unwrap_err()
        .contains("feature disabled by compiler profile: events"));
    let mut awaited = build("async fn Work() int {\n\treturn 1;\n}\nasync fn Read() int {\n\treturn await Work();\n}\nfn Main() {}\n");
    awaited.execution.disabled_features = vec!["await".into()];
    assert!(verifier::verify(&awaited)
        .unwrap_err()
        .contains("feature disabled by compiler profile: await"));
    let mut record = build(
        "struct Counter {\n\tint value;\n}\nfn Main() {\n\tCounter counter = Counter(1);\n}\n",
    );
    record.execution.disabled_features = vec!["struct".into()];
    assert!(verifier::verify(&record)
        .unwrap_err()
        .contains("feature disabled by compiler profile: struct"));
    let source = r#"fn Main() {}
export fn RecordAvailable() bool {
	return vm_feature_available(struct);
}
export fn GenericAvailable() bool {
	return vm_feature_available("generics");
}
export fn JsonAvailable() bool {
	return vm_feature_available("std/json", "Decode");
}
export fn InterfaceAvailable() bool {
	return vm_feature_available("interfaces");
}
"#;
    let module = compiler::compile_with_feature_profile(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
        None,
        None,
        &[],
        &[],
        &["struct".into(), "generics".into()],
    )
    .unwrap();
    let bytes = binary::encode(&module).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), module);
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    for name in ["RecordAvailable", "GenericAvailable", "JsonAvailable"] {
        assert_eq!(vm.invoke(name, &[]).unwrap(), Some(Value::Bool(false)));
    }
    assert_eq!(
        vm.invoke("InterfaceAvailable", &[]).unwrap(),
        Some(Value::Bool(true))
    );
}

#[test]
fn source_profiles_distinguish_assembly_from_ordinary_code_and_unknown_provenance() {
    let ordinary = build("fn Main() {}\nexport fn Available() bool {\n\treturn vm_feature_available(\"assembly\");\n}\n");
    let inactive = build("#if false\n\t#embedl string Data = \"unused.txt\"\n#end\nfn Main() {}\n");
    let assembly = build("fn Main() {}\nexport fn Work() int {\n\t#opcode\n\t\tConst int 42\n\t\tReturn\n\t#end\n}\n");
    assert_eq!(ordinary.execution.source_features, Some(0));
    assert_eq!(inactive.execution.source_features, Some(0));
    assert_eq!(
        assembly.execution.source_features,
        Some(features::SOURCE_ASSEMBLY)
    );
    for module in [&ordinary, &assembly] {
        let bytes = binary::encode(module).unwrap();
        assert_eq!(&binary::decode(&bytes).unwrap(), module);
        let mut vm = Vm::new_with_capabilities(
            Program::link(&bytes, &[]).unwrap(),
            Limits::default(),
            vm::HostCapabilities {
                trusted_source_metadata: true,
                ..Default::default()
            },
        )
        .unwrap();
        vm.disable_features(&["assembly".into()]).unwrap();
        if module.execution.source_features == Some(0) {
            assert_eq!(
                vm.invoke("Available", &[]).unwrap(),
                Some(Value::Bool(false))
            );
        } else {
            assert!(vm
                .invoke("Work", &[])
                .unwrap_err()
                .contains("feature disabled by VM profile: assembly"));
        }
    }
    let mut legacy = ordinary.clone();
    legacy.execution.source_features = None;
    let bytes = binary::encode(&legacy).unwrap();
    assert_eq!(binary::decode(&bytes).unwrap(), legacy);
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(
        vm.invoke("Available", &[]).unwrap(),
        Some(Value::Bool(true))
    );
    vm.disable_features(&["assembly".into()]).unwrap();
    assert!(vm
        .invoke("Available", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: assembly"));
    let mut invalid = ordinary;
    invalid.execution.source_features = Some(0x80);
    assert!(binary::encode(&invalid)
        .unwrap_err()
        .contains("invalid source feature mask"));
}

#[test]
fn compiler_source_profiles_reject_missing_provenance() {
    let ordinary = build("fn Main() {}\n");
    for feature in ["assembly", "resources", "viewnml", "viewnxdart"] {
        let mut module = ordinary.clone();
        module.execution.disabled_features = vec![feature.into()];
        assert!(binary::encode(&module).is_ok());
        module.execution.source_features = None;
        assert!(binary::encode(&module)
            .unwrap_err()
            .contains(&format!("feature disabled by compiler profile: {feature}")));
    }
    let mut legacy = ordinary;
    legacy.execution.source_features = None;
    assert!(binary::encode(&legacy).is_ok());
}

#[test]
fn vm_view_source_profiles_are_independent() {
    let registry = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let forms = [
        (
            "viewnml",
            "component Main() {\n\tviewnml {\n\t\t<Text text=\"Nexa\" />\n\t}\n}\n",
        ),
        (
            "viewnxdart",
            "component Main() {\n\tviewnxdart {\n\t\tText(text: \"Nexa\");\n\t}\n}\n",
        ),
    ];
    for (feature, source) in forms {
        let module = compiler::compile_with_registry(&[source], false, &[], &registry).unwrap();
        let bytes = binary::encode(&module).unwrap();
        assert_eq!(binary::decode(&bytes).unwrap(), module);
        for (disabled, _) in forms {
            let mut vm = Vm::new_with_capabilities(
                Program::link_with_registry(&bytes, &[], &registry).unwrap(),
                Limits::default(),
                vm::HostCapabilities {
                    ui_enabled: true,
                    trusted_source_metadata: true,
                    ..Default::default()
                },
            )
            .unwrap();
            vm.disable_features(&[disabled.into()]).unwrap();
            if disabled == feature {
                assert!(vm
                    .mount()
                    .unwrap_err()
                    .contains(&format!("feature disabled by VM profile: {disabled}")));
            } else {
                vm.mount().unwrap();
            }
        }
    }
}

#[test]
fn untrusted_binary_cannot_hide_source_feature_usage() {
    let mut module = build("fn Main() {}\nexport fn Work() int {\n\t#opcode\n\t\tConst int 42\n\t\tReturn\n\t#end\n}\n");
    module.execution.source_features = Some(0);
    let bytes = binary::encode(&module).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("Work", &[]).unwrap(), Some(Value::Int(42)));
    vm.disable_features(&["assembly".into()]).unwrap();
    assert!(vm
        .invoke("Work", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: assembly"));
}
