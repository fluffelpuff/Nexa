//! Core language constructs, numeric checks and structured control flow.

use nexa::{
    vm::{Limits, Vm},
    *,
};
mod common;
use common::{compiler, Program};

/// Compiles application `source` (`&str`) and returns its encoded NXBC bytes (`Vec<u8>`).
fn build(source: &str) -> Vec<u8> {
    binary::encode(&compiler::compile(&[source], false, &[]).unwrap()).unwrap()
}

/// Compiles `source` (`&str`), links a fresh VM and invokes `entry` (`&str`) without arguments.
/// Returns `Result<Option<Value>>`, propagating linking, initialization and execution errors;
/// compilation and encoding use assertions.
///
/// # Panics
///
/// Panics if source compilation or bytecode encoding fails.
fn run(source: &str, entry: &str) -> Result<Option<Value>> {
    let b = build(source);
    Vm::new(Program::link(&b, &[])?, Limits::default())?.invoke(entry, &[])
}

/// Checks fixture bytecode round-tripping and expected results for generic, interface, range,
/// floating-point, encoding and byte operations.
#[test]
fn language_demo_roundtrip() {
    let b = build(include_str!("fixtures/language.nxsh"));
    let m = binary::decode(&b).unwrap();
    assert_eq!(binary::encode(&m).unwrap(), b);
    let mut vm = Vm::new(Program::link(&b, &[]).unwrap(), Limits::default()).unwrap();
    for name in ["Evaluate", "Generic", "Interface", "MapRange"] {
        assert_eq!(
            vm.invoke(name, &[]).unwrap(),
            Some(Value::Int(42)),
            "{name}"
        );
    }
    assert_eq!(
        vm.invoke("Float", &[]).unwrap(),
        Some(Value::float(4.0).unwrap())
    );
    assert_eq!(
        vm.invoke("Encoding", &[]).unwrap(),
        Some(Value::text("002aff").unwrap())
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
}

/// Rejects invalid numeric literals, assignments to constants and invalid ranges, and checks
/// runtime overflow, conversion and non-finite value validation.
#[test]
fn numeric_errors_and_const_immutability() {
    for src in [
        "export fn Evaluate() int {\n\tconst int n = 1;\n\tn = 2;\n\treturn n;\n}\n",
        "export fn Evaluate() int {\n\tconst int n = 1;\n\tint n = 2;\n\treturn n;\n}\n",
        "const int n = 1;\nstate int n = 1;\nexport fn Evaluate() int {\n\treturn n;\n}\n",
        "const byte n = byte(256);\nexport fn Evaluate() {}\n",
        "export fn Evaluate() {\n\tbyte[] n = byte[]{256};\n}\n",
        "export fn Evaluate() float64 {\n\treturn 1e999;\n}\n",
        "export fn Evaluate() int {\n\treturn 1.5;\n}\n",
        "export fn Evaluate() {\n\tfor int x = range true {\n\t}\n}\n",
    ] {
        assert!(
            compiler::compile(&[src], false, &[]).is_err(),
            "accepted {src}"
        );
    }
    for src in [
        "export fn Evaluate() byte {\n\treturn byte(255) + byte(1);\n}\n",
        "export fn Evaluate() float64 {\n\treturn 1.0 / 0.0;\n}\n",
        "export fn Evaluate() int {\n\treturn int(1e30);\n}\n",
    ] {
        assert!(run(src, "Evaluate").is_err(), "executed {src}");
    }
    assert!(Value::Float64(f64::NAN.to_bits()).validate().is_err());
    assert!(Value::Float64((-0.0f64).to_bits()).validate().is_err());
}

/// Checks array and empty-slice iteration, switch selection and rejection of an unstructured
/// backward jump.
#[test]
fn ranges_and_switches_are_bounded_and_typed() {
    let src = "export fn Evaluate() int {\n\tint total = 0;\n\tfor int i, int v = range int[3]{10, 20, 9} {\n\t\tif i == 2 {\n\t\t\ttotal = total + 3;\n\t\t}\n\t\ttotal = total + v;\n\t}\n\tswitch total {\n\t\tcase 42:\n\t\treturn total;\n\t\tdefault:\n\t\treturn 0;\n\t}\n}\n";
    assert_eq!(run(src, "Evaluate").unwrap(), Some(Value::Int(42)));
    let src = "export fn Evaluate() int {\n\tint total = 0;\n\tfor int i = range int[]{} {\n\t\ttotal = total + i;\n\t}\n\treturn total;\n}\n";
    assert_eq!(run(src, "Evaluate").unwrap(), Some(Value::Int(0)));
    let mut m = compiler::compile(
        &["export fn Evaluate() int {\n\treturn 1;\n}\n"],
        false,
        &[],
    )
    .unwrap();
    m.functions[0].code[0] = Op::Jump(0);
    assert!(verifier::verify(&m).is_err());
}

/// Rejects invalid generic arguments, interface conversions, incompatible method signatures and
/// incorrect generic arity.
#[test]
fn generic_constraints_and_interfaces_reject_bad_types() {
    for source in ["fn Add[T numeric](T x) T {\n\treturn x;\n}\nexport fn Evaluate() bool {\n\treturn Add[bool](true);\n}\n", "interface R {\n\tRead() int;\n}\nstruct S {\n\tint n;\n}\nexport fn Evaluate() {\n\tR x = R(S(1));\n}\n", "interface R {\n\tRead() int;\n}\nstruct S {\n\tint n;\n}\nfn S::Read(self) bool {\n\treturn true;\n}\nfn F[T R](T x) int {\n\treturn x.Read();\n}\nexport fn Evaluate() int {\n\treturn F[S](S(1));\n}\n", "fn F[T](T x) T {\n\treturn x;\n}\nexport fn Evaluate() int {\n\treturn F[int, bool](1);\n}\n"] {
        assert!(compiler::compile(&[source], false, &[]).is_err(), "accepted {source}");
    }
}

/// Checks that byte, float and byte-slice values cross a host contract with the expected types
/// and that the resumed float result is preserved.
#[test]
fn float_byte_host_contract() {
    let r = contracts::parse("function - demo Roundtrip byte,float64,[]byte float64").unwrap();
    let m = compiler::compile_with_registry(&["@use demo \"demo\"\nexport fn Evaluate() float64 {\n\treturn demo::Roundtrip(byte(7), 3.5, byte[]{1, 2});\n}\n"], false, &[], &r).unwrap();
    let b = binary::encode(&m).unwrap();
    let mut vm = Vm::new(
        Program::link_with_registry(&b, &[], &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let vm::Execution::AwaitingHost(req) =
        vm.start(Id::symbol("function", "Evaluate"), &[]).unwrap()
    else {
        panic!("expected host call")
    };
    assert_eq!(req.args[0], Value::Byte(7));
    assert_eq!(req.args[1], Value::float(3.5).unwrap());
    assert_eq!(
        vm.resume(req.sequence, Some(Value::float(7.5).unwrap()))
            .unwrap(),
        vm::Execution::Completed(Some(Value::float(7.5).unwrap()))
    );
}

/// Exercises compact range syntax and structured control flow through the compiler and VM.
#[test]
fn compact_range_and_control_flow() {
    let source = include_str!("fixtures/language.nxsh");
    let m = compiler::compile(&[source], false, &[]).unwrap();
    let f = m
        .functions
        .iter()
        .find(|f| f.name == "RangeControl")
        .unwrap();
    // Loop bodies must remain compact instead of being expanded per iteration.
    assert!(
        f.code.len() < 200,
        "nested range was expanded: {}",
        f.code.len()
    );
    assert_eq!(
        f.code
            .iter()
            .filter(|o| matches!(o, Op::LoopBack(_)))
            .count(),
        2
    );
    assert_eq!(run(source, "RangeControl").unwrap(), Some(Value::Int(42)));
    let full = format!("export fn Evaluate() int {{\n\tint total = 0;\n\tfor int _, int v = range int[]{{{}}} {{\n\t\ttotal = total + v;\n\t}}\n\treturn total;\n}}\n", vec!["1"; 256].join(", "));
    assert_eq!(run(&full, "Evaluate").unwrap(), Some(Value::Int(256)));
    let cases = [
        ("export fn Evaluate() int {\n\tfor int _, int v = range int[]{42} {\n\t\treturn v;\n\t}\n\treturn 0;\n}\n", 42),
        ("export fn Evaluate() int {\n\tint total = 42;\n\tfor int _, int v = range int[]{1, 2} {\n\t\tcontinue;\n\t}\n\treturn total;\n}\n", 42),
        ("export fn Evaluate() int {\n\tint total = 42;\n\tfor int _, int v = range int[]{1, 2} {\n\t\tbreak;\n\t}\n\treturn total;\n}\n", 42),
        ("export fn Evaluate() int {\n\tint total = 0;\n\tfor int _, int v = range int[]{1, 2, 3} {\n\t\tif v == 2 {\n\t\t\tcontinue;\n\t\t} else {\n\t\t\ttotal = total + v;\n\t\t}\n\t}\n\treturn total;\n}\n", 4),
        ("export fn Evaluate() int {\n\tint n = 0;\n\tint[] values = int[]{20, 22};\n\tfor int _, int v = range values {\n\t\tvalues = append(values, 1);\n\t\tn = n + v;\n\t}\n\treturn n;\n}\n", 42),
        ("export fn Evaluate() int {\n\tint n = 0;\n\tswitch 1 {\n\t\tcase 1:\n\t\tn = 42;\n\t\tbreak;\n\t\tdefault:\n\t\tn = 1;\n\t}\n\treturn n;\n}\n", 42),
    ];
    for (src, want) in cases {
        assert_eq!(
            run(src, "Evaluate").unwrap(),
            Some(Value::Int(want)),
            "{src}"
        );
    }
    for src in [
        "export fn Evaluate() {\n\tbreak;\n}\n",
        "export fn Evaluate() {\n\tcontinue;\n}\n",
        "export fn Evaluate() {\n\tswitch 1 {\n\t\tcase 1:\n\t\tcontinue;\n\t}\n}\n",
    ] {
        assert!(compiler::compile(&[src], false, &[]).is_err(), "{src}");
    }
}

/// Checks that the independent verifier rejects malformed structured loop control-flow edges.
#[test]
fn verifier_guards_structured_loop_edges() {
    let mut m = compiler::compile(&["export fn Evaluate() {}"], false, &[]).unwrap();
    let main = m
        .functions
        .iter_mut()
        .find(|f| f.name == "Evaluate")
        .unwrap();
    main.code = vec![
        Op::Const(Value::Bool(true)),
        Op::JumpFalse(3),
        Op::LoopEnter,
        Op::Const(Value::Bool(true)),
        Op::JumpFalse(6),
        Op::LoopBack(2),
        Op::Return,
    ];
    assert!(verifier::verify(&m).is_err(), "branch bypasses loop entry");
    m.functions[0].code = vec![
        Op::LoopEnter,
        Op::Const(Value::Bool(true)),
        Op::JumpFalse(6),
        Op::LoopEnter,
        Op::Const(Value::Bool(true)),
        Op::LoopBack(0),
        Op::LoopBack(3),
    ];
    assert!(verifier::verify(&m).is_err(), "crossing loop regions");
    m.functions[0].code = vec![
        Op::LoopEnter,
        Op::Const(Value::Bool(true)),
        Op::JumpFalse(4),
        Op::LoopBack(0),
        Op::Return,
    ];
    let b = binary::encode(&m).unwrap();
    let mut vm = Vm::new(
        Program::link(&b, &[]).unwrap(),
        Limits {
            fuel: 300_000,
            ..Limits::default()
        },
    )
    .unwrap();
    assert_eq!(
        vm.start(Id::symbol("function", "Evaluate"), &[]).unwrap(),
        vm::Execution::Paused
    );
    assert_eq!(vm.resume_execution().unwrap(), vm::Execution::Paused);
    vm.stop_execution().unwrap();
    assert!(vm.resume_execution().is_err());
}

/// Exercises explicit generic specialization and alias resolution and rejects incompatible uses.
#[test]
fn explicit_generics_and_aliases() {
    assert_eq!(
        run(include_str!("fixtures/language.nxsh"), "Inferred").unwrap(),
        Some(Value::Int(42))
    );
    let src = "fn Identity[T](T v) T {\n\treturn v;\n}\nfn Wrap[T](T v) T {\n\treturn Identity[T](v);\n}\nexport fn Evaluate() int {\n\treturn Wrap[int](42);\n}\n";
    assert_eq!(run(src, "Evaluate").unwrap(), Some(Value::Int(42)));
    let src = "@use math2 \"std/math\"\nexport fn Evaluate() int {\n\treturn math2::Abs(-42);\n}\n";
    assert_eq!(run(src, "Evaluate").unwrap(), Some(Value::Int(42)));
    for src in [
        "fn Pair[T](T a, T b) T {\n\treturn a;\n}\nexport fn Evaluate() int {\n\treturn Pair[int](42, true);\n}\n",
        "fn Numeric[T numeric](T v) T {\n\treturn v;\n}\nexport fn Evaluate() bool {\n\treturn Numeric[bool](true);\n}\n",
        "fn NoInference[T]() int {\n\treturn 42;\n}\nexport fn Evaluate() int {\n\treturn NoInference();\n}\n",
        "@use a \"std/math\"\n@use a \"std/strings\"\nexport fn Evaluate() {}\n",
        "@use a \"std/math\"\n@use b \"std/math\"\nexport fn Evaluate() {}\n",
    ] {
        assert!(compiler::compile(&[src], false, &[]).is_err(), "accepted {src}");
    }
}

/// Generic argument rewriting handles deeply nested explicit calls and rejects omitted type arguments.
#[test]
fn nested_generic_expression_specialization() {
    for explicit in [false, true] {
        let mut expr = "42".to_owned();
        for _ in 0..80 {
            expr = if explicit {
                format!("Identity[int]({expr})")
            } else {
                format!("Identity({expr})")
            };
        }
        let source = format!("fn Identity[T](T v) T {{\n\treturn v;\n}}\nexport fn Evaluate() int {{\n\treturn {expr};\n}}\n");
        if explicit {
            assert_eq!(run(&source, "Evaluate").unwrap(), Some(Value::Int(42)));
        } else {
            assert!(compiler::compile(&[&source], false, &[]).is_err());
        }
    }
}

#[test]
fn go_style_slice_bounds_and_spread() {
    let source = r#"export fn Evaluate() int {
	int[4] a = int[4]{1, 2, 3, 4};
	int[] b = a[1: 3];
	int[] c = a[: 2];
	int[] d = a[2:];
	int[] e = a[:];
	int[] joined = append(b, c...);
	joined = append(joined, d...);
	joined = append(joined, int[]{}...);
	joined = append(joined, 9);
	return len(joined) * 100 + joined[0] * 10 + joined[6] + len(e);
}
export fn Bytes() byte[] {
	byte[] a = byte[]{1, 2, 255};
	return append(a[: 1], a[1:]...);
}
export fn Nested() int {
	return 10 + len(append(int[]{1}, int[]{2, 3}...)[1:]);
}
fn Join[T](T[] a, T[] b) T[] {
	return append(a, b[:]...);
}
export fn Generic() int {
	return len(Join[int](int[]{1}, int[]{2, 3}));
}
"#;
    assert_eq!(run(source, "Evaluate").unwrap(), Some(Value::Int(733)));
    assert_eq!(
        run(source, "Bytes").unwrap(),
        Some(
            Value::make(
                Type::Slice(std::sync::Arc::new(Type::Byte)),
                vec![Value::Byte(1), Value::Byte(2), Value::Byte(255)]
            )
            .unwrap()
        )
    );
    assert_eq!(run(source, "Nested").unwrap(), Some(Value::Int(12)));
    assert_eq!(run(source, "Generic").unwrap(), Some(Value::Int(3)));
}

#[test]
fn slice_and_spread_evaluate_operands_once_in_order() {
    let source = r#"state int calls = 0;
fn Source() int[] {
	calls = calls * 10 + 1;
	return int[]{1, 2, 3};
}
fn Lower() int {
	calls = calls * 10 + 2;
	return 1;
}
fn Tail() int[] {
	calls = calls * 10 + 3;
	return int[]{4};
}
export fn Evaluate() int {
	int[] result = append(Source()[Lower():], Tail()...);
	return calls * 100 + len(result);
}
"#;
    assert_eq!(run(source, "Evaluate").unwrap(), Some(Value::Int(12303)));
    assert_eq!(run("export fn Evaluate() int {\n\tint[] a = int[]{1, 2};\n\treturn len(append(a, a...));\n}\n", "Evaluate").unwrap(), Some(Value::Int(4)));
    assert_eq!(
        run(
            "export fn Evaluate() int {\n\tint[] a = int[]{};\n\treturn len(a[:]);\n}\n",
            "Evaluate"
        )
        .unwrap(),
        Some(Value::Int(0))
    );
}

#[test]
fn slice_and_spread_invalid_types_and_bounds() {
    for source in [
        "export fn Evaluate() {\n\tint[] a = int[]{1};\n\tint[] b = append(a, byte[]{2}...);\n}\n",
        "export fn Evaluate() {\n\tint[] a = int[]{1};\n\tint[] b = append(a, 2...);\n}\n",
        "export fn Evaluate() {\n\tint[1] a = int[1]{1};\n\tint[] b = append(a, a...);\n}\n",
        "export fn Evaluate() {\n\tint[] a = int[]{1};\n\tint[] b = a[true:];\n}\n",
        "export fn Evaluate() {\n\tint a = 1;\n\tint[] b = a[:];\n}\n",
        "export fn Evaluate() {\n\tint[] a = int[]{1};\n\tint b = len(a...);\n}\n",
        "export fn Evaluate() {\n\tint[] a = int[]{1};\n\tint[] b = append(a, a..., a);\n}\n",
        "export fn Evaluate() {\n\tint[] a = int[]{1};\n\tint[] b = a[0: 1: 1];\n}\n",
    ] {
        assert!(
            compiler::compile(&[source], false, &[]).is_err(),
            "accepted {source}"
        );
    }
    for source in [
        "export fn Evaluate() int {\n\tint[] a = int[]{1};\n\treturn len(a[2:]);\n}\n",
        "export fn Evaluate() int {\n\tint[] a = int[]{1};\n\treturn len(a[: 2]);\n}\n",
        "export fn Evaluate() int {\n\tint[] a = int[]{1};\n\treturn len(a[1: 0]);\n}\n",
        "export fn Evaluate() int {\n\tint[] a = int[]{1};\n\treturn len(a[-1:]);\n}\n",
    ] {
        assert!(run(source, "Evaluate").is_err(), "executed {source}");
    }
}

/// `alias::name()` refers to the import even when a variable, parameter, constant or
/// state has the same name as the alias; the value keeps its own meaning.
#[test]
fn values_may_share_the_name_of_an_import_alias() {
    let library = compiler::compile_named(
        &["export fn Twice(int n) int {\n\treturn n * 2;\n}\nexport async fn Later() int {\n\treturn 1;\n}\n"],
        true,
        Some("demo/math"),
        &[],
        &contracts::Registry::default(),
    )
    .unwrap();
    let libs = [("demo/math".to_owned(), binary::encode(&library).unwrap())];
    let source = r#"@use(
	demo::math,
	strings,
)

const int strings = 5;
fn Pair() (int, int) {
	return 1, 2;
}

fn Local() int {
	int math = 3;
	return math::Twice(math) + math;
}

fn Parameter(int math) int {
	return math::Twice(math::Twice(math));
}

export fn Variable() int {
	return Local();
}

export fn Argument() int {
	return Parameter(2);
}

export fn Multiple() int {
	int math, int other = Pair();
	return math::Twice(math + other);
}

export fn Constant() int {
	const int math = 4;
	return math::Twice(math) + strings::Len("abc") + strings;
}

export async fn Awaited() int {
	int math = 6;
	int one = await math::Later();
	return one + math;
}
"#;
    let app = compiler::compile(&[source], false, &libs).unwrap();
    let bytes = binary::encode(&app).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    for (name, expected) in [
        ("Variable", 9),
        ("Argument", 8),
        ("Multiple", 6),
        ("Constant", 16),
        ("Awaited", 7),
    ] {
        assert_eq!(
            vm.invoke(name, &[]).unwrap(),
            Some(Value::Int(expected)),
            "{name}"
        );
    }
    let state = "@use demo::math\n\nstate int math = 7;\n\nexport fn State() int {\n\treturn math::Twice(math);\n}\n";
    let app = compiler::compile(&[state], false, &libs).unwrap();
    let bytes = binary::encode(&app).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &libs).unwrap(), Limits::default()).unwrap();
    assert_eq!(vm.invoke("State", &[]).unwrap(), Some(Value::Int(14)));
    assert_eq!(
        compiler::compile(
            &["export fn Evaluate() int {\n\tint missing = 1;\n\treturn missing::Twice(1);\n}\n"],
            false,
            &[],
        )
        .unwrap_err(),
        "source 1, line 3: unknown module missing"
    );
}

/// Named fields initialize generic structs in any order, also nested, inside a generic
/// function and across several type parameters.
#[test]
fn generic_structs_accept_named_fields() {
    let source = "struct Box[T any] {\n\tT value;\n}\n\nstruct Pair[K comparable, V any] {\n\tK key;\n\tV val;\n}\n\nfn Wrap[T any](T v) Box[T] {\n\treturn Box[T]{value: v};\n}\n\nexport fn Evaluate() int {\n\tPair[int, string] p = Pair[int, string]{val: \"two\", key: 2};\n\tBox[Box[int]] nested = Box[Box[int]]{value: Box[int]{value: 30}};\n\treturn p.key + nested.value.value + Wrap[int](10).value;\n}\n";
    assert_eq!(run(source, "Evaluate").unwrap(), Some(Value::Int(42)));
    let program = |literal: &str| {
        format!(
            "struct Box[T any] {{\n\tT value;\n}}\n\nexport fn Evaluate() {{\n\tBox[string] b = {literal};\n}}\n"
        )
    };
    let valid = program("Box[string]{value: \"x\"}");
    assert!(compiler::compile(&[&valid], false, &[]).is_ok());
    for wrong in [
        "Box[string]{other: \"x\"}",
        "Box[string]{value: 1}",
        "Box[string, int]{value: \"x\"}",
        "Box{value: \"x\"}",
    ] {
        assert!(
            compiler::compile(&[&program(wrong)], false, &[]).is_err(),
            "accepted {wrong}"
        );
    }
}

/// `SecureZeroize` overwrites the variable, field or element it is given. It returns
/// `false` only while another value still holds the same bytes.
#[test]
fn secure_zeroize_wipes_the_named_storage() {
    let prelude = "@use std::crypto::utils\n\nstruct Keys {\n\tbyte[] secret;\n}\n\nstate byte[] master = byte[]{};\nstate int calls = 0;\n\nfn Make() byte[] {\n\treturn byte[]{9, 9, 9};\n}\n\nfn Next() int {\n\tcalls = calls + 1;\n\treturn 0;\n}\n\n";
    for (body, expected) in [
        ("byte[] k = byte[]{1, 2};\n\tbool wiped = utils::SecureZeroize(k);\n\treturn wiped && len(k) == 0;", true),
        ("byte[] k = Make();\n\tif !utils::SecureZeroize(k) {\n\t\treturn false;\n\t}\n\treturn len(k) == 0;", true),
        ("master = Make();\n\tbool wiped = utils::SecureZeroize(master);\n\treturn wiped && len(master) == 0;", true),
        ("Keys s = Keys{secret: Make()};\n\tbool wiped = utils::SecureZeroize(s.secret);\n\treturn wiped && len(s.secret) == 0;", true),
        ("Keys[] list = Keys[]{Keys{secret: Make()}};\n\tbool wiped = utils::SecureZeroize(list[Next()].secret);\n\treturn wiped && len(list[0].secret) == 0 && calls == 1;", true),
        ("byte[] k = Make();\n\tint n = 0;\n\tfor int i, byte b = range k {\n\t\tn = n + 1;\n\t}\n\treturn utils::SecureZeroize(k);", true),
        ("byte[] k = Make();\n\tbyte[] other = k;\n\tbool wiped = utils::SecureZeroize(k);\n\treturn wiped || len(k) != 0 || len(other) != 3;", false),
        ("return utils::SecureZeroize(Make());", true),
    ] {
        let source = format!("{prelude}export fn Evaluate() bool {{\n\t{body}\n}}\n");
        assert_eq!(
            run(&source, "Evaluate").unwrap(),
            Some(Value::Bool(expected)),
            "{body}"
        );
    }
}

/// Checks that short-circuiting in constants still type-checks the skipped operand without
/// evaluating it.
#[test]
fn constant_short_circuit_checks_the_skipped_operand() {
    for (constant, message) in [
        ("false && 42", "constant operand mismatch"),
        ("true || MissingName", "unknown constant MissingName"),
        ("false && true + true", "numeric operand mismatch"),
        ("false && 1 > \"x\"", "constant operand mismatch"),
        ("true && 1 / 0 > 0", "zero divisor"),
        (
            "true || map[int, int]{1: true} == map[int, int]{}",
            "map member type mismatch",
        ),
    ] {
        let source = format!("const bool A = {constant};\n");
        let error = compiler::compile(&[&source], false, &[]).unwrap_err();
        assert!(error.contains(message), "{constant}: {error}");
    }
    let source = "const bool A = false && 1 / 0 > 0;\nconst bool B = true || -(9223372036854775807 + 1) > 0;\nconst bool C = false && byte(300) > byte(0);\nconst bool D = true || map[int, int]{1 + 1: 10, 2 + 1: 20} == map[int, int]{};\nexport fn Evaluate() bool {\n\treturn !A && B && !C && D;\n}\n";
    assert_eq!(run(source, "Evaluate").unwrap(), Some(Value::Bool(true)));
}

/// Checks that a minus sign belongs to an integer literal: it converts to float types and
/// reaches the smallest int, while values outside the range stay errors.
#[test]
fn negative_integer_literals() {
    let source = "const int Smallest = -9223372036854775808;\nexport fn Evaluate() bool {\n\tfloat32 a = -1;\n\tfloat64 b = -2;\n\tint c = -9223372036854775808;\n\treturn a < float32(0) && b < float64(0) && c == Smallest && c == -9223372036854775807 - 1;\n}\n";
    assert_eq!(run(source, "Evaluate").unwrap(), Some(Value::Bool(true)));
    for (expression, message) in [
        ("9223372036854775808", "integer out of range"),
        ("-9223372036854775809", "integer out of range"),
        ("1 - 9223372036854775808", "integer out of range"),
        ("byte(0) + -1", "expected"),
    ] {
        let source = format!("export fn Evaluate() int {{\n\treturn {expression};\n}}\n");
        let error = compiler::compile(&[&source], false, &[]).unwrap_err();
        assert!(error.contains(message), "{expression}: {error}");
    }
    let error = compiler::compile(
        &["export fn Evaluate() byte {\n\tbyte a = -1;\n\treturn a;\n}\n"],
        false,
        &[],
    )
    .unwrap_err();
    assert!(error.contains("byte out of range"), "{error}");
}

/// Checks that formatting keeps two minus signs apart, so that they never become `--`.
#[test]
fn formatting_keeps_double_minus_apart() {
    let source = "export fn Evaluate() int {\n\tint b = 1;\n\treturn - -b;\n}\n";
    let formatted = nexa_compiler::compiler::formatter::format(source).unwrap();
    assert_eq!(formatted, source);
    assert_eq!(run(&formatted, "Evaluate").unwrap(), Some(Value::Int(1)));
}

/// Checks that `++` and `--` work on every number type, with the limits of that type,
/// and on nothing else.
#[test]
fn increment_and_decrement_follow_the_type() {
    let source = "state byte kept = 1;\nexport fn Evaluate() bool {\n\tbyte a = 254;\n\ta++;\n\tfloat32 b = 1.5;\n\tb--;\n\tfloat64 c = 1.5;\n\tc++;\n\tint d = 1;\n\tfor byte i = 0; i < byte(3); i++ {\n\t\td++;\n\t}\n\tkept++;\n\treturn a == byte(255) && b == float32(0.5) && c == 2.5 && d == 4 && kept == byte(2);\n}\n";
    assert_eq!(run(source, "Evaluate").unwrap(), Some(Value::Bool(true)));
    for (start, operator) in [("byte a = 255;", "a++;"), ("byte a = 0;", "a--;")] {
        let source = format!("export fn Evaluate() {{\n\t{start}\n\t{operator}\n}}\n");
        assert!(run(&source, "Evaluate").is_err(), "{start} {operator}");
    }
    for start in ["string a = \"x\";", "bool a = true;"] {
        let source = format!("export fn Evaluate() {{\n\t{start}\n\ta++;\n}}\n");
        let error = compiler::compile(&[&source], false, &[]).unwrap_err();
        assert!(
            error.contains("numeric operand required"),
            "{start}: {error}"
        );
    }
}

/// Checks that messages name declarations as the author wrote them.
#[test]
fn errors_use_the_written_names() {
    for (source, message) in [
        (
            "fn Same[T any](T v) T {\n\treturn v;\n}\nexport fn Evaluate() int {\n\treturn Same[int](1, 2);\n}\n",
            "argument count for Same",
        ),
        (
            "struct C {\n\tint v;\n}\nfn C::Get(self) int {\n\treturn self.v;\n}\nfn C::Get(self) int {\n\treturn 1;\n}\n",
            "duplicate method Get",
        ),
    ] {
        let error = compiler::compile(&[source], false, &[]).unwrap_err();
        assert!(error.contains(message), "{message}: {error}");
        assert!(!error.contains("_nexa_"), "{error}");
    }
}

/// Checks which methods write to the caller's variable: only those that use events of
/// `self`.
#[test]
fn only_event_methods_change_their_receiver() {
    let source = "struct C {\n\tint value;\n\tevent Changed(int value);\n}\nfn C::Put(self, int n) {\n\tself.value = n;\n}\nfn C::PutAndRaise(self, int n) {\n\tself.value = n;\n\temit self.Changed(n);\n}\nexport fn Evaluate() bool {\n\tC a;\n\ta.Put(5);\n\tint first = a.value;\n\ta.PutAndRaise(6);\n\tC b = a;\n\tb.PutAndRaise(8);\n\treturn first == 0 && a.value == 6 && b.value == 8;\n}\n";
    assert_eq!(run(source, "Evaluate").unwrap(), Some(Value::Bool(true)));
}

#[test]
fn else_if_takes_the_first_true_condition() {
    let source = "export fn Pick(int n) int {\n\tif n < 0 {\n\t\treturn 1;\n\t} else if n == 0 {\n\t\treturn 2;\n\t} else if n < 10 {\n\t\tint small = n;\n\t\treturn small;\n\t} else {\n\t\treturn 100;\n\t}\n}\nexport fn NoElse(int n) int {\n\tint out = 0;\n\tfor int i = 0; i < 4; i++ {\n\t\tif i == n {\n\t\t\tout = out + 1;\n\t\t} else if i == 3 {\n\t\t\tout = out + 10;\n\t\t}\n\t}\n\treturn out;\n}\n";
    let source = format!("fn Main() {{}}\n{source}");
    let module = |source: &str| {
        let registry = nexa::contracts::Registry::default();
        nexa_compiler::compiler::compile_named_for_language(
            &[source],
            false,
            None,
            &[],
            &registry,
            Language::PlusPlus,
        )
        .unwrap()
    };
    let bytes = binary::encode(&module(&source)).unwrap();
    let program = Program::link(&bytes, &[]).unwrap();
    let mut vm = Vm::new(program, Limits::default()).unwrap();
    for (n, expected) in [(-5, 1), (0, 2), (7, 7), (10, 100)] {
        assert_eq!(
            vm.invoke("Pick", &[Value::Int(n)]).unwrap(),
            Some(Value::Int(expected))
        );
    }
    for (n, expected) in [(0, 11), (3, 1), (9, 10)] {
        assert_eq!(
            vm.invoke("NoElse", &[Value::Int(n)]).unwrap(),
            Some(Value::Int(expected))
        );
    }
    // The same instructions as the nested form.
    let nested = "fn Main() {}\nexport fn F(int n) int {\n\tif n == 0 {\n\t\treturn 1;\n\t} else {\n\t\tif n == 1 {\n\t\t\treturn 2;\n\t\t}\n\t}\n\treturn 3;\n}\n";
    let flat = "fn Main() {}\nexport fn F(int n) int {\n\tif n == 0 {\n\t\treturn 1;\n\t} else if n == 1 {\n\t\treturn 2;\n\t}\n\treturn 3;\n}\n";
    assert_eq!(module(nested).functions, module(flat).functions);
    let short = flat.replace("else if", "elseif");
    assert_eq!(module(&short).functions, module(flat).functions);
}

#[test]
fn elseif_means_else_if() {
    use nexa_compiler::compiler::formatter::{check, format};
    let canonical = "fn Main() {\n\tif true {\n\t} else if false {\n\t\tstring s = \"} elseif x {\";\n\t} else if true {\n\t}\n}\n";
    for source in [
        canonical.replace("} else if false", "} elseif false"),
        canonical.replace("} else if", "}\n\telseif"),
        canonical.replace("} else if", "}elseif"),
    ] {
        assert_eq!(format(&source).unwrap(), canonical, "{source}");
        assert_eq!(check(&source).is_ok(), source.contains("} elseif false"));
    }
    assert_eq!(format(canonical).unwrap(), canonical);
}
