//! The JIT must give exactly the interpreter's results: the same values, the
//! same errors at the same instruction, the same instruction charges, pauses
//! and budget errors. The code in the `#jit` block runs once in a VM whose
//! `jit` feature is switched off and once with machine code, and both runs are
//! compared.
#![cfg(all(
    feature = "runtime",
    feature = "jit",
    not(feature = "without-int"),
    not(feature = "without-byte"),
    not(feature = "without-float64"),
    not(feature = "without-bool")
))]
use nexa::{
    linker::Program,
    vm::{Execution, Limits, Vm},
    *,
};
use nexa_compiler::compiler;

const SOURCE: &str = "fn Main() {}

#jit
\tfn fib(int n) int {
\t\tif n < 2 {
\t\t\treturn n;
\t\t}
\t\treturn fib(n - 1) + fib(n - 2);
\t}

\texport fn Fib(int n) int {
\t\treturn fib(n);
\t}

\texport fn Sum(int n) int {
\t\tint total = 0;
\t\tfor int i = 0; i < n; i++ {
\t\t\ttotal = total + i;
\t\t}
\t\treturn total;
\t}

\texport fn Mix(int n) float64 {
\t\tfloat64 x = 0.5;
\t\tfor int i = 0; i < n; i++ {
\t\t\tx = x * 1.0001 + float64(i) / 3.0;
\t\t}
\t\treturn x;
\t}

\texport fn Collatz(int n) int {
\t\tint m = n;
\t\tint steps = 0;
\t\tfor m != 1 {
\t\t\tif m % 2 == 0 {
\t\t\t\tm = m / 2;
\t\t\t} else {
\t\t\t\tm = 3 * m + 1;
\t\t\t}
\t\t\tsteps++;
\t\t}
\t\treturn steps;
\t}

\texport fn Bytes(byte a, byte b) byte {
\t\treturn a * b;
\t}

\texport fn ByteSub(byte a, byte b) byte {
\t\treturn a - b + byte(1);
\t}

\texport fn ByteDiv(byte a, byte b) byte {
\t\treturn a / b + a % b;
\t}

\texport fn Div(int a, int b) int {
\t\treturn a / b;
\t}

\texport fn Rem(int a, int b) int {
\t\treturn a % b;
\t}

\texport fn Square(int a) int {
\t\treturn a * a;
\t}

\texport fn Add(int a, int b) int {
\t\treturn a + b - 1;
\t}

\texport fn Negate(int a) int {
\t\treturn -a;
\t}

\texport fn ToByte(int a) byte {
\t\treturn byte(a);
\t}

\texport fn ToInt(float64 x) int {
\t\treturn int(x);
\t}

\texport fn FloatToByte(float64 x) byte {
\t\treturn byte(x);
\t}

\texport fn FloatDiv(float64 a, float64 b) float64 {
\t\treturn a / b;
\t}

\texport fn FloatNeg(float64 a) float64 {
\t\treturn -a * 2.0;
\t}

\texport fn Compare(float64 a, float64 b) bool {
\t\treturn a < b || a == b && !(a <= b);
\t}

\texport fn Logic(bool a, bool b) bool {
\t\treturn !a && b || a == b;
\t}

\texport fn Ordered(byte a, byte b, int c, int d) bool {
\t\treturn a < b && c <= d;
\t}
\texport fn Words(string word, int n) int {
\t\tint total = 0;
\t\tfor int i = 0; i < n; i++ {
\t\t\tstring w = word;
\t\t\tif w == \"ab\" {
\t\t\t\ttotal = total + 1;
\t\t\t}
\t\t\tif !(w == \"c\") {
\t\t\t\ttotal = total + 2;
\t\t\t}
\t\t}
\t\treturn total;
\t}

\texport fn Pick(int n, string a, string b) string {
\t\tif n % 2 == 0 {
\t\t\treturn a;
\t\t}
\t\treturn b;
\t}

\texport fn Grow(int n) int {
\t\tint[] v = int[]{};
\t\tfor int i = 0; i < n; i++ {
\t\t\tv = append(v, i);
\t\t}
\t\tint[] w = v;
\t\tfor int i = 0; i < n; i++ {
\t\t\tv[i] = v[i] * 2;
\t\t}
\t\tint total = 0;
\t\tfor int x = range v {
\t\t\ttotal = total + x;
\t\t}
\t\tif n > 0 {
\t\t\ttotal = total + w[n - 1] * 1000;
\t\t}
\t\treturn total + len(w);
\t}

\texport fn Grid(int n) int {
\t\tint[][] g = int[][]{int[]{0, 0}, int[]{1}};
\t\tint[][] h = g;
\t\tfor int i = 0; i < n; i++ {
\t\t\tg[i % 2][0] = g[i % 2][0] + i;
\t\t\tg[1] = append(g[1], i);
\t\t}
\t\treturn g[0][0] * 1000 + len(g[1]) * 10 + h[0][0] + len(h[1]);
\t}

\texport fn Count(int n) int {
\t\tmap[int, int] m = map[int, int]{};
\t\tfor int i = 0; i < n; i++ {
\t\t\tm[i % 7] = unwrapOr(m[i % 7], 0) + i;
\t\t}
\t\t?int missing = m[100];
\t\tint total = len(m) * 1000;
\t\tif !isSome(missing) {
\t\t\ttotal = total + unwrapOr(m[3], -1);
\t\t}
\t\treturn total;
\t}

\texport fn At(int i, int j) int {
\t\tint[][] g = int[][]{int[]{1, 2}, int[]{3}};
\t\tg[i][j] = 9;
\t\tint[] v = g[i];
\t\treturn v[j] + v[0];
\t}

\texport fn Names(int n) string {
\t\tstring[] s = string[]{\"a\", \"b\"};
\t\tfor int i = 0; i < n; i++ {
\t\t\ts = append(s, s[i % 2]);
\t\t}
\t\ts[0] = \"z\";
\t\tint[] tail = int[]{len(s), len(s[2:])};
\t\treturn s[(n + tail[1]) % len(s)];
\t}

\texport fn Rows(int n) int[] {
\t\tint[] v = int[]{};
\t\tfor int i = 0; i < n; i++ {
\t\t\tv = append(v, i * i);
\t\t}
\t\treturn v;
\t}

\texport fn Total(int[] v, map[string, int] m) int {
\t\tint total = 0;
\t\tfor int x = range v {
\t\t\ttotal = total + x;
\t\t}
\t\treturn total + unwrapOr(m[\"k\"], 0);
\t}
#end

export fn Fmod(float64 a, float64 b) float64 {
\treturn a % b;
}

export fn Region(int n, string s) string {
\tstring label = s;
\tint total = 0;
\t#jit
\t\tfor int i = 0; i < n; i++ {
\t\t\ttotal = total + i % 3;
\t\t\tif i % 5 == 0 {
\t\t\t\tlabel = s;
\t\t\t}
\t\t}
\t#end
\tif total > 5 {
\t\treturn label;
\t}
\treturn \"\";
}

fn plain(int n) int {
\tint total = 0;
\tfor int i = 0; i < n; i++ {
\t\ttotal = total + i;
\t}
\treturn total;
}

export fn Plain(int n) int {
\treturn plain(n);
}

export fn Text(string s) string {
\treturn s;
}
";

fn program() -> Vec<u8> {
    let module = compiler::compile_named_for_language(
        &[SOURCE],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    binary::encode(&module).unwrap()
}

const NATIVE: bool = cfg!(all(target_arch = "aarch64", target_os = "macos"));

/// A VM for the program; without `jit` the `jit` feature is switched off.
fn vm(bytes: &[u8], jit: bool, limits: Limits) -> Vm {
    let mut vm = Vm::new(Program::link(bytes, &[]).unwrap(), limits).unwrap();
    if !jit {
        vm.disable_features(&["jit".to_string()]).unwrap();
    }
    vm
}

/// Run to completion across pauses. Returns the result and the number of pauses.
fn run(
    vm: &mut Vm,
    name: &str,
    args: &[Value],
) -> (std::result::Result<Option<Value>, String>, u32) {
    let id = vm.entry(name).unwrap();
    let mut pauses = 0;
    let mut execution = vm.start(id, args);
    loop {
        match execution {
            Ok(Execution::Paused) => {
                pauses += 1;
                execution = vm.resume_execution();
            }
            Ok(Execution::Completed(value)) => return (Ok(value), pauses),
            Ok(other) => panic!("unexpected execution state {other:?}"),
            Err(error) => return (Err(error), pauses),
        }
    }
}

/// Run one call in both modes and require identical outcomes and charges.
fn same(bytes: &[u8], limits: Limits, budget: Option<u64>, name: &str, args: &[Value]) -> Vm {
    let mut reference = vm(bytes, false, limits);
    let mut jit = vm(bytes, true, limits);
    reference.set_shared_fuel_budget(budget);
    jit.set_shared_fuel_budget(budget);
    let expected = run(&mut reference, name, args);
    let actual = run(&mut jit, name, args);
    assert_eq!(actual, expected, "{name}{args:?} with budget {budget:?}");
    assert_eq!(
        jit.shared_fuel_remaining(),
        reference.shared_fuel_remaining(),
        "instruction charges of {name}{args:?} with budget {budget:?}"
    );
    jit
}

fn int(n: i64) -> Value {
    Value::Int(n)
}
fn byte(n: u8) -> Value {
    Value::Byte(n)
}
fn float(x: f64) -> Value {
    Value::float(x).unwrap()
}

const BIG: Option<u64> = Some(1 << 40);

fn cases() -> Vec<(&'static str, Vec<Value>)> {
    vec![
        ("Fib", vec![int(20)]),
        ("Sum", vec![int(0)]),
        ("Sum", vec![int(1000)]),
        ("Sum", vec![int(250_000)]),
        ("Mix", vec![int(500)]),
        ("Collatz", vec![int(27)]),
        ("Bytes", vec![byte(16), byte(15)]),
        ("Bytes", vec![byte(16), byte(16)]),
        ("ByteSub", vec![byte(3), byte(3)]),
        ("ByteSub", vec![byte(3), byte(4)]),
        ("ByteSub", vec![byte(255), byte(0)]),
        ("ByteDiv", vec![byte(200), byte(7)]),
        ("ByteDiv", vec![byte(200), byte(0)]),
        ("Div", vec![int(-7), int(2)]),
        ("Div", vec![int(7), int(0)]),
        ("Div", vec![int(i64::MIN), int(-1)]),
        ("Div", vec![int(i64::MIN), int(1)]),
        ("Rem", vec![int(-7), int(2)]),
        ("Rem", vec![int(7), int(0)]),
        ("Rem", vec![int(i64::MIN), int(-1)]),
        ("Square", vec![int(-3)]),
        ("Square", vec![int(3_037_000_500)]),
        ("Square", vec![int(-3_037_000_499)]),
        ("Add", vec![int(i64::MAX), int(0)]),
        ("Add", vec![int(i64::MAX), int(1)]),
        ("Add", vec![int(i64::MIN), int(0)]),
        ("Negate", vec![int(5)]),
        ("Negate", vec![int(i64::MIN)]),
        ("ToByte", vec![int(255)]),
        ("ToByte", vec![int(256)]),
        ("ToByte", vec![int(-1)]),
        ("ToInt", vec![float(-2.7)]),
        ("ToInt", vec![float(9.2e18)]),
        ("ToInt", vec![float(i64::MIN as f64)]),
        ("ToInt", vec![float(1e19)]),
        ("FloatToByte", vec![float(255.9)]),
        ("FloatToByte", vec![float(-0.5)]),
        ("FloatToByte", vec![float(256.0)]),
        ("FloatToByte", vec![float(0.0)]),
        ("FloatDiv", vec![float(1.0), float(3.0)]),
        ("FloatDiv", vec![float(1.0), float(0.0)]),
        ("FloatDiv", vec![float(1e308), float(1e-308)]),
        ("FloatDiv", vec![float(0.0), float(-5.0)]),
        ("FloatNeg", vec![float(0.0)]),
        ("FloatNeg", vec![float(1e308)]),
        ("FloatNeg", vec![float(-1.5)]),
        ("Compare", vec![float(1.0), float(2.0)]),
        ("Compare", vec![float(2.0), float(2.0)]),
        ("Compare", vec![float(3.0), float(2.0)]),
        ("Logic", vec![Value::Bool(false), Value::Bool(true)]),
        ("Logic", vec![Value::Bool(true), Value::Bool(false)]),
        ("Logic", vec![Value::Bool(true), Value::Bool(true)]),
        ("Ordered", vec![byte(1), byte(2), int(-3), int(-3)]),
        ("Ordered", vec![byte(2), byte(1), int(0), int(1)]),
        ("Text", vec![Value::text("x").unwrap()]),
        ("Region", vec![int(100), Value::text("r").unwrap()]),
        ("Words", vec![Value::text("ab").unwrap(), int(50)]),
        ("Words", vec![Value::text("a").unwrap(), int(50)]),
        ("Words", vec![Value::text("c").unwrap(), int(50)]),
        (
            "Pick",
            vec![int(4), Value::text("a").unwrap(), Value::text("b").unwrap()],
        ),
        (
            "Pick",
            vec![int(3), Value::text("a").unwrap(), Value::text("b").unwrap()],
        ),
        ("Fmod", vec![float(7.5), float(2.0)]),
        ("Grow", vec![int(0)]),
        ("Grow", vec![int(1)]),
        ("Grow", vec![int(3000)]),
        ("Grid", vec![int(200)]),
        ("Count", vec![int(500)]),
        ("At", vec![int(0), int(1)]),
        ("At", vec![int(1), int(0)]),
        ("At", vec![int(1), int(1)]),
        ("At", vec![int(2), int(0)]),
        ("At", vec![int(-1), int(0)]),
        ("Names", vec![int(0)]),
        ("Names", vec![int(41)]),
        ("Rows", vec![int(50)]),
        (
            "Total",
            vec![ints(&[1, 2, 3]), words(&[("k", 10), ("x", 1)])],
        ),
        ("Total", vec![ints(&[]), words(&[])]),
    ]
}

fn ints(values: &[i64]) -> Value {
    Value::make(
        Type::Slice(std::sync::Arc::new(Type::Int)),
        values.iter().map(|n| int(*n)).collect(),
    )
    .unwrap()
}

fn words(entries: &[(&str, i64)]) -> Value {
    let mut values = Vec::new();
    for (key, value) in entries {
        values.push(Value::text(key).unwrap());
        values.push(int(*value));
    }
    Value::make(
        Type::Map(
            std::sync::Arc::new(Type::String),
            std::sync::Arc::new(Type::Int),
        ),
        values,
    )
    .unwrap()
}

#[test]
fn every_case_matches_the_interpreter() {
    let bytes = program();
    for (name, args) in cases() {
        let jit = same(&bytes, Limits::default(), BIG, name, &args);
        let statistics = jit.jit_statistics();
        if NATIVE && !matches!(name, "Text" | "Plain" | "Fmod") {
            assert!(
                statistics.rejected == 0 && statistics.entries >= 1,
                "{name}{args:?}: {statistics:?}"
            );
        }
    }
}

#[test]
fn only_marked_code_is_translated() {
    let bytes = program();
    let module = binary::decode(&bytes).unwrap();
    assert!(module.jit, "the compiler sets the JIT flag");
    for f in &module.functions {
        let marked = f.code.iter().any(|op| matches!(op, Op::JitMark));
        // Helpers the compiler adds, such as the one for `s[2:]`, are not
        // code of the block.
        let expected = !matches!(
            f.name.as_str(),
            "Main" | "Text" | "Plain" | "plain" | "Fmod"
        ) && !f.name.starts_with("_nexa_");
        assert_eq!(marked, expected, "{}", f.name);
    }
    let jit = vm(&bytes, true, Limits::default());
    let statistics = jit.jit_statistics();
    if NATIVE {
        // Every marked function is translated when the program is loaded.
        assert_eq!(statistics.rejected, 0, "{statistics:?}");
        assert!(statistics.compiled >= 20, "{statistics:?}");
    } else {
        assert_eq!(statistics.compiled, 0);
    }
    // Unmarked code never runs as machine code, however hot.
    let mut jit = vm(&bytes, true, Limits::default());
    let compiled = jit.jit_statistics().compiled;
    assert_eq!(
        run(&mut jit, "Plain", &[int(200_000)]).0,
        Ok(Some(int(19_999_900_000)))
    );
    let statistics = jit.jit_statistics();
    assert_eq!(statistics.entries, 0, "{statistics:?}");
    assert_eq!(statistics.compiled, compiled);
}

#[test]
fn a_program_without_jit_has_no_flag_and_no_machine_code() {
    // The same program without the directives, indented as `nexac fmt` wants.
    let mut source = String::new();
    let mut depth = 0;
    for line in SOURCE.lines() {
        match line.trim() {
            "#jit" => depth += 1,
            "#end" if depth > 0 => depth -= 1,
            _ => {
                source.push_str(line.strip_prefix(&"\t".repeat(depth)).unwrap_or(line));
                source.push('\n');
            }
        }
    }
    let module = compiler::compile_named_for_language(
        &[source.as_str()],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(!module.jit);
    assert!(module.functions.iter().all(|f| !f
        .code
        .iter()
        .any(|op| matches!(op, Op::JitMark | Op::JitEnd))));
    let bytes = binary::encode(&module).unwrap();
    let mut jit = vm(&bytes, true, Limits::default());
    assert_eq!(run(&mut jit, "Fib", &[int(15)]).0, Ok(Some(int(610))));
    assert_eq!(jit.jit_statistics().compiled, 0);
    assert_eq!(jit.jit_statistics().entries, 0);
}

#[test]
fn machine_code_runs_on_supported_hosts() {
    let bytes = program();
    let jit = same(&bytes, Limits::default(), BIG, "Fib", &[int(15)]);
    let statistics = jit.jit_statistics();
    if NATIVE {
        assert!(statistics.entries > 1000, "{statistics:?}");
        assert!(statistics.instructions > 10_000, "{statistics:?}");
    } else {
        assert_eq!(statistics.entries, 0);
    }
}

#[test]
fn string_comparisons_run_in_machine_code() {
    let bytes = program();
    let jit = same(
        &bytes,
        Limits::default(),
        BIG,
        "Words",
        &[Value::text("ab").unwrap(), int(500)],
    );
    // Within one quantum the loop never leaves machine code.
    if NATIVE {
        assert_eq!(
            jit.jit_statistics().entries,
            1,
            "{:?}",
            jit.jit_statistics()
        );
    }
}

#[test]
fn a_region_in_a_function_body_runs_as_machine_code() {
    let bytes = program();
    let args = [int(30_000), Value::text("done").unwrap()];
    let jit = same(&bytes, Limits::default(), BIG, "Region", &args);
    if NATIVE {
        let statistics = jit.jit_statistics();
        assert!(statistics.instructions > 100_000, "{statistics:?}");
    }
    for n in [0, 1, 4, 5] {
        same(
            &bytes,
            Limits::default(),
            BIG,
            "Region",
            &[int(n), Value::text("x").unwrap()],
        );
    }
}

#[test]
fn shared_budget_errors_happen_at_the_same_instruction() {
    let bytes = program();
    for budget in (0..400).chain([1_000, 5_000, 12_345]) {
        for (name, args) in [
            ("Sum", vec![int(60)]),
            ("Fib", vec![int(6)]),
            ("Collatz", vec![int(7)]),
            ("Region", vec![int(40), Value::text("r").unwrap()]),
            ("Words", vec![Value::text("ab").unwrap(), int(12)]),
            ("Grow", vec![int(20)]),
            ("Grid", vec![int(6)]),
            ("Count", vec![int(12)]),
            ("Names", vec![int(5)]),
        ] {
            same(&bytes, Limits::default(), Some(budget), name, &args);
        }
    }
}

#[test]
fn small_quanta_pause_at_the_same_places() {
    let bytes = program();
    for fuel in [1, 2, 3, 5, 7, 64, 1000] {
        let limits = Limits {
            fuel,
            ..Limits::default()
        };
        for (name, args) in [
            ("Sum", vec![int(300)]),
            ("Fib", vec![int(8)]),
            ("Mix", vec![int(50)]),
            ("Div", vec![int(1), int(0)]),
            ("Region", vec![int(300), Value::text("r").unwrap()]),
            ("Words", vec![Value::text("a").unwrap(), int(40)]),
            (
                "Pick",
                vec![int(2), Value::text("x").unwrap(), Value::text("y").unwrap()],
            ),
            ("Grow", vec![int(100)]),
            ("Grid", vec![int(30)]),
            ("Count", vec![int(40)]),
            ("At", vec![int(2), int(0)]),
            ("Names", vec![int(20)]),
            ("Rows", vec![int(20)]),
        ] {
            same(&bytes, limits, BIG, name, &args);
        }
    }
}

#[test]
fn memory_limits_give_the_same_outcome() {
    let bytes = program();
    for task in [0usize, 64, 200, 400, 1_000, 4_000] {
        let mut limits = Limits::default();
        limits.memory.task = task;
        for (name, args) in [
            ("Sum", vec![int(30)]),
            ("Fib", vec![int(7)]),
            ("Region", vec![int(30), Value::text("r").unwrap()]),
            ("Words", vec![Value::text("ab").unwrap(), int(20)]),
        ] {
            same(&bytes, limits, BIG, name, &args);
        }
    }
}

#[test]
fn disabling_the_feature_turns_the_jit_off() {
    let bytes = program();
    let mut jit = vm(&bytes, false, Limits::default());
    assert_eq!(run(&mut jit, "Fib", &[int(10)]).0, Ok(Some(int(55))));
    assert_eq!(jit.jit_statistics().entries, 0);
}

#[test]
fn code_the_jit_cannot_translate_is_a_compile_error() {
    for (source, line, message) in [
        (
            "fn Main() {}\n#jit\n\tfn F(float64 a) float64 {\n\t\treturn a % 2.0;\n\t}\n#end\n",
            3,
            "#jit code in F cannot be translated",
        ),
        (
            "fn Main() {\n\tfloat64 x = 1.5;\n\t#jit\n\t\tx = x % 2.0;\n\t#end\n}\n",
            3,
            "#jit code in Main cannot be translated",
        ),
        (
            "fn Main() {}\n#jit\n\tconst int A = 1;\n#end\n",
            2,
            "the #jit block contains no function or statement to translate",
        ),
        ("#jit\nfn Main() {}\n", 1, "#jit needs a matching #end"),
    ] {
        let error = compiler::compile_named_for_language(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
        )
        .err()
        .unwrap_or_else(|| panic!("{source} compiled"));
        assert!(error.contains(message), "{error}");
        assert!(
            error.contains(&format!(":{line}:")) || error.contains(&format!("line {line}")),
            "{error}"
        );
    }
}

#[test]
fn the_verifier_rejects_marks_it_cannot_translate() {
    let bytes = program();
    let mut module = binary::decode(&bytes).unwrap();
    let fmod = module
        .functions
        .iter()
        .position(|f| f.name == "Fmod")
        .unwrap();
    module.functions[fmod].code.insert(0, Op::JitMark);
    let error = verifier::verify(&module).unwrap_err();
    assert!(error.contains("#jit code cannot be translated"), "{error}");
    // JitMark needs an empty operand stack.
    let mut module = binary::decode(&bytes).unwrap();
    let f = &mut module.functions[fmod];
    f.code.insert(1, Op::JitMark);
    assert!(verifier::verify(&module).is_err());
}

#[test]
fn known_results() {
    let bytes = program();
    let mut jit = vm(&bytes, true, Limits::default());
    assert_eq!(run(&mut jit, "Fib", &[int(25)]).0, Ok(Some(int(75_025))));
    assert_eq!(run(&mut jit, "Sum", &[int(100)]).0, Ok(Some(int(4950))));
    assert_eq!(run(&mut jit, "Collatz", &[int(27)]).0, Ok(Some(int(111))));
    assert_eq!(
        run(&mut jit, "Div", &[int(-7), int(2)]).0,
        Ok(Some(int(-3)))
    );
    assert_eq!(
        run(&mut jit, "Rem", &[int(-7), int(2)]).0,
        Ok(Some(int(-1)))
    );
    assert_eq!(
        run(&mut jit, "FloatNeg", &[float(0.0)]).0,
        Ok(Some(float(0.0)))
    );
    assert!(run(&mut jit, "Div", &[int(1), int(0)]).0.is_err());
}

/// `ToText` and `Concat` come from text in views; NexaAssembly reaches them
/// directly. Machine code runs both through VM helpers; when the memory limits
/// leave no room, the interpreter runs the instruction and fails there.
const TEXT_ASSEMBLY: &str = "fn Main() -> void { Return; }

export fn Label(int) -> string locals(string) {
\tJitMark;
\tConst \"n=\";
\tStoreLocal 1;
\tLoopEnter;
\tLoadLocal 0;
\tConst 0;
\tLe int;
\tNot;
\tJumpFalse 19;
\tLoadLocal 1;
\tLoadLocal 0;
\tToText;
\tConcat;
\tStoreLocal 1;
\tLoadLocal 0;
\tConst 1;
\tSub int;
\tStoreLocal 0;
\tLoopBack 3;
\tLoadLocal 1;
\tReturn;
}
";

#[test]
fn strings_are_joined_in_machine_code() {
    let module = nexa_compiler::compiler::assembly::compile(
        &[TEXT_ASSEMBLY],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        None,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(module.jit);
    let bytes = binary::encode(&module).unwrap();
    let mut jit = vm(&bytes, true, Limits::default());
    assert_eq!(
        run(&mut jit, "Label", &[int(3)]).0,
        Ok(Some(Value::text("n=321").unwrap()))
    );
    if NATIVE {
        let statistics = jit.jit_statistics();
        // The strings stay in machine code: one entry for the whole loop.
        assert_eq!(
            (statistics.compiled, statistics.entries),
            (1, 1),
            "{statistics:?}"
        );
    }
    for n in [0, 1, 7, 300] {
        same(&bytes, Limits::default(), BIG, "Label", &[int(n)]);
    }
    for budget in 0..120 {
        same(&bytes, Limits::default(), Some(budget), "Label", &[int(9)]);
    }
    for fuel in [1, 2, 3, 5, 64] {
        let limits = Limits {
            fuel,
            ..Limits::default()
        };
        same(&bytes, limits, BIG, "Label", &[int(30)]);
    }
    for task in [0usize, 16, 64, 200, 1_000] {
        let mut limits = Limits::default();
        limits.memory.task = task;
        same(&bytes, limits, BIG, "Label", &[int(40)]);
    }
}

#[test]
fn a_memory_limit_reached_while_joining_fails_like_the_interpreter() {
    let module = nexa_compiler::compiler::assembly::compile(
        &[TEXT_ASSEMBLY],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        None,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let bytes = binary::encode(&module).unwrap();
    // Machine code that started and then had to leave a join to the
    // interpreter, which reported the memory error.
    let mut started_then_failed = false;
    for task in (200..4_000).step_by(20) {
        let mut limits = Limits::default();
        limits.memory.task = task;
        let jit = same(&bytes, limits, BIG, "Label", &[int(60)]);
        let mut again = vm(&bytes, true, limits);
        let outcome = run(&mut again, "Label", &[int(60)]).0;
        if again.jit_statistics().entries > 0 && outcome.is_err() {
            started_then_failed = true;
        }
        drop(jit);
    }
    assert!(started_then_failed || !NATIVE);
}

/// Collections that grow in machine code meet the task and shared memory
/// limits at the same instruction as in the interpreter, and machine code
/// really runs for some of these limits before it leaves to the interpreter.
#[test]
fn collections_meet_memory_limits_like_the_interpreter() {
    let bytes = program();
    let cases = [
        ("Grow", vec![int(80)]),
        ("Grid", vec![int(40)]),
        ("Count", vec![int(60)]),
        ("Names", vec![int(30)]),
        ("Rows", vec![int(40)]),
    ];
    let mut started_then_failed = false;
    for task in (500..20_000).step_by(250) {
        let mut limits = Limits::default();
        limits.memory.task = task;
        for (name, args) in &cases {
            same(&bytes, limits, BIG, name, args);
            let mut again = vm(&bytes, true, limits);
            let outcome = run(&mut again, name, args).0;
            if again.jit_statistics().instructions > 20 && outcome.is_err() {
                started_then_failed = true;
            }
        }
    }
    for shared in (2_000..30_000).step_by(500) {
        for (name, args) in &cases {
            // The list of disabled features counts as shared memory: switch
            // off a feature of the same name length that the program does not
            // use, so both VMs start with the same memory.
            let mut reference = vm(&bytes, false, Limits::default());
            let mut jit = vm(&bytes, true, Limits::default());
            jit.disable_features(&["tls".to_string()]).unwrap();
            reference.set_shared_memory_budget(Some(shared)).unwrap();
            jit.set_shared_memory_budget(Some(shared)).unwrap();
            let expected = run(&mut reference, name, args);
            let actual = run(&mut jit, name, args);
            assert_eq!(
                actual, expected,
                "{name}{args:?} with shared memory {shared}"
            );
        }
    }
    assert!(started_then_failed || !NATIVE);
}

/// A slice grows in place in machine code: appending many members stays fast.
#[test]
fn collections_change_in_place_in_machine_code() {
    let bytes = program();
    let jit = same(&bytes, Limits::default(), BIG, "Grow", &[int(20_000)]);
    if NATIVE {
        let statistics = jit.jit_statistics();
        assert!(statistics.instructions > 200_000, "{statistics:?}");
    }
}
