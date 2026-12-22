//! Bytecode that is valid but was not written by the compiler.
//!
//! Instructions of compiled programs are replaced, removed and renumbered. Whatever
//! the verifier still accepts is run, with arguments of all sizes, events, timers
//! and host answers. NexaAssembly source is changed word by word in the same way.
//! Programs may fail, but nothing may panic or hang.
//!
//! NEXA_FUZZ_SEED is the first seed and NEXA_FUZZ_CASES the number of cases.
use nexa::{
    binary,
    contracts::{component_event_id, event_id, Component, Registry},
    linker,
    ui::Patch,
    verifier,
    vm::{Execution, HostCapabilities, Limits, MemoryLimits, Vm},
    HostEvent, Language, Module, Op, Type, Value,
};
use nexa_compiler::compiler::{self, assembly, formatter};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::Instant,
};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const DATA: &str = r#"@use strings "std/strings"
@use math "std/math"

struct Point {
	int x;
	int y;
}

struct Box[T any] {
	T item;
}

enum Color: byte {
	Red = 1,
	Green = 2
}

interface Shape {
	Area() int;
}

fn Point::Area(self) int {
	return self.x * self.y;
}

fn Measure[S Shape](S shape) int {
	return shape.Area();
}

fn Fib(int n) int {
	if n < 2 {
		return n;
	}
	return Fib(n - 1) + Fib(n - 2);
}

fn Both(int a) (int, error) {
	if a == 0 {
		return 0, error("zero");
	}
	return 100 / a, nil;
}

state int total = 0;
persist string log = "";

export fn Numbers(int a, int b) int {
	int[] xs = int[]{a, b, 3};
	int[3] fixed = int[3]{1, 2, 3};
	for int i = 0; i < len(xs); i++ {
		total = total % 1000 + xs[i] % 100 + fixed[i % 3];
	}
	xs = append(xs, total);
	xs[0] = b;
	int[] part = xs[1: ];
	int v, error e = Both(a);
	if e != nil {
		total = strings::Len(errorMessage(e)) + v;
	}
	Point p = Point{x: a % 100, y: 7};
	return total + Measure[Point](p) + Fib(a % 8) + part[0] + math::Abs(b % 50);
}

export fn Text(string s, int n) string {
	string out = strings::ToUpper(s);
	for int i = 0; i < n % 5; i++ {
		out = strings::Join(string[]{out, "x"}, "");
	}
	map[string, int] m = map[string, int]{"a": 1, "b": n};
	for string k, int v = range m {
		log = strings::Join(strings::Split(strings::Join(string[]{log, k}, ""), "a"), "");
		total = total % 1000 + v % 100;
	}
	m = remove(m, "a");
	m = set(m, "c", len(m));
	?int found = none(int);
	if n % 3 == 0 {
		found = some(unwrapOr(found, n));
	}
	if isSome(found) {
		total = unwrap(found) % 1000;
	}
	Box[string] box = Box[string]{out};
	Color c = Color(byte(1 + n % 2));
	switch c {
	case Color::Red:
		total = unwrapOr(found, len(m)) % 1000;
		return strings::Join(string[]{box.item, log}, "");
	default:
		return strings::Join(strings::Split(out, "E"), "e");
	}
}

export fn Bytes(int n) byte[] {
	byte[] data = byte[]{1, 2, byte(n % 200)};
	for int i, byte v = range data {
		data[i] = v + byte(i);
	}
	return data[0: len(data) - n % 2];
}

fn Main() {
	int a = Numbers(3, 4);
	string s = Text("nexa", a);
}
"#;

const TASKS: &str = r#"#registry
	function host::Get(int) -> int
#end

@use host

event Added(int n);

struct Probe {
	int value;
	event Changed(int value);
}

fn Probe::Set(self, int n) {
	self.value = n;
	emit self.Changed(n);
}

state int seen = 0;
state int[] history = int[]{};

onevent Added(int n) {
	history = append(history, n % 100);
}

async onevent Added(int n) {
	seen = await host::Get(n % 1000);
}

async fn Fetch(int n) int {
	int got = await host::Get(n);
	return got % 1000;
}

export async fn Run(int n) int {
	Probe p;
	onevent p.Changed(int v) {
		seen = v % 77;
	}
	p.Set(n);
	int a = await Fetch(n % 10);
	emit Added(a);
	int b = await host::Get(a + len(history));
	return a + b % 100;
}

export fn Spread(int n) {
	for int i = 0; i < n % 6; i++ {
		emit Added(i);
	}
}

fn Main() {
}
"#;

const TIMERS: &str = r#"state int ticks = 0;
persist int[] kept = int[]{1};

async fn Later() {
	ticks = ticks % 100 + 1;
}

export fn Start(int ms, bool again) {
	scheduleTimer(Later, ms % 50 + 1, again);
}

export fn Stop() {
	cancelTimer(Later);
	cancelTask(Later);
}

virtual component Main() {
	timer every 10 {
		kept = append(kept[: 1], ticks);
	}
}
"#;

const VIEW: &str = r#"#registry
	component column() {
		slot content;
	}
	component text(string text) {
	}
	component button(string text) {
		event click();
	}
#end

component Row(int id) {
	state int hits = 0;
	event picked(int value);

	on mount {
		hits = id;
	}

	timer every 10 {
		hits++;
	}

	fn pick() {
		hits++;
		emit picked(hits);
	}

	viewnml {
		<column>
			<text>{id}:{hits}</text>
			<button text="pick" on:click={pick}/>
		</column>
	}
}

component Main() {
	state int[] items = int[]{1, 2, 3};
	state int last = 0;
	computed twice = last * 2;

	fn got(int value) {
		last = value % 100;
		if len(items) < 5 {
			items = append(items, value % 100 + 10);
		}
	}

	fn drop() {
		if len(items) > 0 {
			items = items[1: ];
		}
	}

	viewnml {
		<column>
			<button text="drop" on:click={drop}/>
			<if when={len(items) > 1}>
				<for each={items} as="item" key={item}>
					<Row id={item} on:picked={got}/>
				</for>
				<else><text text="few"/></else>
			</if>
			<text>{last}/{twice}</text>
		</column>
	}
}
"#;

fn components() -> Registry {
    let mut registry = Registry::default();
    for component in [
        Component::named("column").slot("content"),
        Component::named("text").property("text", Type::String),
        Component::named("button")
            .property("text", Type::String)
            .event("click", &[]),
    ] {
        registry.register_component(component).unwrap();
    }
    registry
        .declare_function("host::Get", &[Type::Int], Some(Type::Int))
        .unwrap();
    registry
}

fn corpus() -> Vec<Module> {
    [
        (DATA, Language::PlusPlus),
        (TASKS, Language::PlusPlus),
        (TIMERS, Language::Sharp),
        (VIEW, Language::Sharp),
    ]
    .into_iter()
    .map(|(source, language)| {
        let source = formatter::format(source).unwrap();
        compiler::compile_named_for_language(
            &[&source],
            false,
            None,
            &[],
            &Registry::default(),
            language,
        )
        .unwrap_or_else(|e| panic!("{e}\n{source}"))
    })
    .collect()
}

fn number(rng: &mut Rng) -> i64 {
    match rng.below(8) {
        0 => i64::MIN,
        1 => i64::MAX,
        2 => -1,
        3 => 0,
        4 => 1 << rng.below(62),
        5 => -(rng.below(100) as i64),
        _ => rng.below(100) as i64,
    }
}

/// Another constant of the same type.
fn constant(rng: &mut Rng, value: &Value) -> Value {
    match value {
        Value::Int(_) => Value::Int(number(rng)),
        Value::Byte(_) => Value::Byte(number(rng) as u8),
        Value::Bool(b) => Value::Bool(!b),
        Value::String(_) => {
            let text = ["", "a", "é€\u{1f600}", "a\0b", "                    "][rng.below(5)];
            Value::text(text).unwrap()
        }
        other => other.clone(),
    }
}

/// An index near the old one, or anywhere.
fn index(rng: &mut Rng, old: u64, length: usize) -> u64 {
    match rng.below(5) {
        0 => old.wrapping_add(1),
        1 => old.wrapping_sub(1),
        2 => u64::MAX,
        3 => length as u64,
        _ => rng.below(length.max(1)) as u64,
    }
}

fn mutate(rng: &mut Rng, module: &mut Module, donors: &[Op]) {
    use Op::*;
    for _ in 0..1 + rng.below(3) {
        let count = module.functions.len();
        let f = rng.below(count);
        let ids: Vec<_> = module.functions.iter().map(|f| f.id).collect();
        let states = module.states.len();
        let function = &mut module.functions[f];
        if function.code.is_empty() {
            continue;
        }
        let length = function.code.len();
        let locals = function.locals.len();
        let pc = rng.below(length);
        match rng.below(10) {
            0 => function.code[pc] = donors[rng.below(donors.len())].clone(),
            1 => function
                .code
                .insert(pc, donors[rng.below(donors.len())].clone()),
            2 => {
                function.code.remove(pc);
            }
            3 => function.code.swap(pc, rng.below(length)),
            4 => function
                .code
                .insert(pc, [Pop, Return, Not, Len, Index][rng.below(5)].clone()),
            5 if locals > 0 => {
                let ty = function.locals[rng.below(locals)].clone();
                function.locals[rng.below(locals)] = ty;
            }
            _ => match &mut function.code[pc] {
                Const(value) => *value = constant(rng, value),
                LoadLocal(i) | StoreLocal(i) => *i = index(rng, *i, locals),
                LoadState(i) | StoreState(i) => *i = index(rng, *i, states),
                Jump(to) | JumpFalse(to) | LoopBack(to) => *to = index(rng, *to, length),
                JumpFalseBlock(to, end) => {
                    if rng.below(2) == 0 {
                        *to = index(rng, *to, length);
                    } else {
                        *end = index(rng, *end, length);
                    }
                }
                Call(id) | AwaitCall(id) | DeferCall(id) => *id = ids[rng.below(count)],
                Make(_, n) => *n = index(rng, *n, 8),
                Field(i) | SetField(i) => *i = index(rng, *i, 4),
                Add(t) | Sub(t) | Mul(t) | Div(t) | Rem(t) => {
                    let t = t.clone();
                    function.code[pc] = [Add, Sub, Mul, Div, Rem][rng.below(5)](t);
                }
                Eq(t) | Lt(t) | Le(t) => {
                    let t = t.clone();
                    function.code[pc] = [Eq, Lt, Le][rng.below(3)](t);
                }
                _ => function.code[pc] = donors[rng.below(donors.len())].clone(),
            },
        }
    }
}

fn argument(rng: &mut Rng, ty: &Type) -> Option<Value> {
    Some(match ty {
        Type::Int => Value::Int(number(rng)),
        Type::Byte => Value::Byte(number(rng) as u8),
        Type::Bool => Value::Bool(rng.below(2) == 0),
        Type::String => Value::text(["", "nexa", "é€", "aaaaaaaaaaaaaaaa"][rng.below(4)]).ok()?,
        _ => return None,
    })
}

/// Answers a few requests of the host.
fn answer(rng: &mut Rng, vm: &mut Vm, mut execution: nexa::Result<Execution>) {
    for _ in 0..4 {
        let _ = vm.take_patches();
        execution = match execution {
            Ok(Execution::AwaitingHost(request)) => {
                if rng.below(5) == 0 {
                    let _ = vm.reject(request.sequence);
                    return;
                }
                let value = match rng.below(4) {
                    0 => None,
                    1 => Some(Value::Bool(true)),
                    _ => Some(Value::Int(number(rng))),
                };
                vm.resume(request.sequence, value)
            }
            _ => return,
        };
    }
}

fn run(rng: &mut Rng, module: &Module, bytes: &[u8], registry: &Registry) {
    let Ok(program) = linker::Program::link_with_registry(bytes, &[], registry) else {
        return;
    };
    let limits = Limits {
        fuel: 20_000,
        memory: MemoryLimits {
            state: 1 << 20,
            task: 1 << 20,
        },
    };
    let host = HostCapabilities {
        ui_enabled: true,
        ..HostCapabilities::default()
    };
    let Ok(mut vm) = Vm::new_with_capabilities(program, limits, host) else {
        return;
    };
    let view = module.language == Language::Sharp;
    let mut generation = 0;
    let mut listeners = vec![];
    for step in 0..24 {
        let choice = if step == 0 && view { 9 } else { rng.below(10) };
        match choice {
            0..=4 => {
                let exported: Vec<_> = module.functions.iter().filter(|f| f.exported).collect();
                if exported.is_empty() {
                    continue;
                }
                let function = exported[rng.below(exported.len())];
                let Some(args) = function
                    .signature
                    .args
                    .iter()
                    .map(|t| argument(rng, t))
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                if let Some(id) = vm.entry(&function.name) {
                    let execution = vm.start(id, &args);
                    answer(rng, &mut vm, execution);
                }
            }
            5 => {
                if let Ok(Some(execution)) = vm.poll() {
                    answer(rng, &mut vm, Ok(execution));
                }
            }
            6 => {
                let _ = vm.advance_time(rng.below(40) as u32);
            }
            7 if !listeners.is_empty() => {
                let node = listeners[rng.below(listeners.len())];
                let click = component_event_id("button", "click");
                let execution = vm.dispatch(generation, node, click, &[]);
                answer(rng, &mut vm, execution);
            }
            8 => {
                if let Ok(snapshot) = vm.persistent_snapshot() {
                    let _ = vm.restore_persistent(&snapshot);
                }
            }
            9 if view => {
                if vm.mounted() {
                    let _ = vm.unmount();
                } else {
                    let _ = vm.mount();
                }
            }
            _ => {}
        }
        let batch = vm.take_patches();
        if !batch.patches.is_empty() {
            generation = batch.generation;
            for patch in batch.patches {
                match patch {
                    Patch::Listen { node, .. } => listeners.push(node),
                    Patch::Unlisten { node, .. } => listeners.retain(|&n| n != node),
                    Patch::Clear => listeners.clear(),
                    _ => {}
                }
            }
        }
    }
}

/// Returns whether the changed module was still valid and therefore ran.
fn case(corpus: &[Module], donors: &[Op], registry: &Registry, seed: u64) -> bool {
    let mut rng = Rng(seed);
    let mut module = corpus[rng.below(corpus.len())].clone();
    mutate(&mut rng, &mut module, donors);
    if verifier::verify(&module).is_err() {
        return false;
    }
    let Ok(bytes) = binary::encode(&module) else {
        return false;
    };
    let decoded = binary::decode(&bytes).expect("an encoded valid module decodes");
    assert_eq!(decoded, module, "encoding changes the module");
    run(&mut rng, &module, &bytes, registry);
    true
}

/// Runs `case` for every seed; it says whether the input was still a valid program.
fn drive(case: impl Fn(u64) -> bool + Sync) {
    let number = |name: &str, default| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(default)
    };
    let first = number("NEXA_FUZZ_SEED", 1);
    let cases = number("NEXA_FUZZ_CASES", 3000).clamp(1, 100_000_000);
    let next = AtomicU64::new(0);
    let ran = AtomicU64::new(0);
    let failures = Mutex::new(Vec::<(String, u64)>::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, Ordering::Relaxed);
                if at >= cases {
                    return;
                }
                let seed = first.wrapping_add(at);
                let started = Instant::now();
                let error = match catch_unwind(AssertUnwindSafe(|| case(seed))) {
                    Ok(valid) => {
                        ran.fetch_add(u64::from(valid), Ordering::Relaxed);
                        // Debug builds check the VM's caches against the full walk,
                        // so they need much longer for the same program.
                        let limit = if cfg!(debug_assertions) { 30 } else { 5 };
                        if started.elapsed().as_secs() < limit {
                            continue;
                        }
                        format!("takes {} s", started.elapsed().as_secs())
                    }
                    Err(panic) => format!(
                        "panic: {}",
                        panic
                            .downcast_ref::<String>()
                            .map(String::as_str)
                            .or_else(|| panic.downcast_ref::<&str>().copied())
                            .unwrap_or("?")
                    ),
                };
                let kind: String = error.chars().take(60).collect();
                let mut failures = failures.lock().unwrap();
                if failures.len() < 8 && !failures.iter().any(|f| f.0.starts_with(&kind)) {
                    failures.push((error, seed));
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    println!(
        "{cases} cases from seed {first}, {} still valid and run",
        ran.load(Ordering::Relaxed)
    );
    let report: Vec<String> = failures
        .iter()
        .map(|(error, seed)| format!("NEXA_FUZZ_SEED={seed} NEXA_FUZZ_CASES=1: {error}"))
        .collect();
    assert!(failures.is_empty(), "{}", report.join("\n"));
}

#[test]
fn changed_but_valid_bytecode() {
    let corpus = corpus();
    let registry = components();
    let donors: Vec<Op> = corpus
        .iter()
        .flat_map(|m| m.functions.iter().flat_map(|f| f.code.clone()))
        .collect();
    drive(|seed| case(&corpus, &donors, &registry, seed));
}

fn assemble(source: &str, registry: &Registry) -> nexa::Result<Module> {
    assembly::compile(&[source], false, None, &[], registry, None)
}

/// The NexaAssembly programs of the tests and of the documentation.
fn assembly_corpus() -> Vec<String> {
    let mut sources: Vec<String> = include_str!("assembly.rs")
        .split("r#\"")
        .skip(1)
        .filter_map(|rest| rest.split_once("\"#").map(|(source, _)| source.into()))
        .collect();
    let guide = include_str!("../docs/ASSEMBLY.md");
    let example = guide.split_once("```nxasm\n").unwrap().1;
    sources.push(example.split_once("\n```").unwrap().0.into());
    sources
}

/// The words and punctuation of `source`, each with the white space in front of it.
/// Comments are left out.
fn words(source: &str) -> Vec<&str> {
    let mut words = vec![];
    let (mut start, mut at) = (0, 0);
    while let Some(c) = source[at..].chars().next() {
        let rest = &source[at..];
        if c.is_whitespace() {
            at += c.len_utf8();
        } else if rest.starts_with("//") {
            at += rest.find('\n').unwrap_or(rest.len());
            start = at;
        } else {
            at += if c == '"' {
                rest[1..].find('"').map_or(rest.len(), |n| n + 2)
            } else if c.is_alphanumeric() || c == '_' {
                rest.find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(rest.len())
            } else {
                c.len_utf8()
            };
            words.push(&source[start..at]);
            start = at;
        }
    }
    words
}

/// Words that can take each other's place without breaking the syntax.
const CLASSES: [&[&str]; 6] = [
    &["Add", "Sub", "Mul", "Div", "Rem"],
    &["Eq", "Lt", "Le"],
    &["int", "byte", "bool", "string", "float64"],
    &["Call", "AwaitCall", "DeferCall"],
    &["Jump", "JumpFalse", "LoopBack"],
    &["public", "private"],
];

/// Statements that leave the operand stack as it was.
const NEUTRAL: [&str; 6] = [
    " LoopEnter;",
    " Const 1; Pop;",
    " LoadLocal 0; Pop;",
    " LoadState 0; Pop;",
    " LoadLocal 0; StoreLocal 0;",
    " Const true; JumpFalse 0;",
];

/// The statement around word `at`, as a range of words.
fn statement(words: &[&str], at: usize) -> std::ops::Range<usize> {
    let ends = |w: &&str| w.ends_with(';') || w.ends_with('{') || w.ends_with('}');
    let start = words[..at].iter().rposition(ends).map_or(0, |i| i + 1);
    let end = words[at..].iter().position(ends).map_or(at, |i| at + i);
    start..end.max(start) + 1
}

fn change_text(rng: &mut Rng, source: &str, donors: &[String]) -> String {
    let mut words = words(source);
    for _ in 0..1 + rng.below(3) {
        if words.is_empty() {
            break;
        }
        let at = rng.below(words.len());
        let donor = donors[rng.below(donors.len())].as_str();
        match rng.below(12) {
            0 => words[at] = donor,
            1 => words.insert(at, donor),
            2 => {
                words.remove(at);
            }
            3 => {
                let other = rng.below(words.len());
                words.swap(at, other);
            }
            // A whole statement twice, somewhere else, or not at all.
            4 => {
                let copy: Vec<_> = words[statement(&words, at)].to_vec();
                let to = statement(&words, rng.below(words.len())).start;
                words.splice(to..to, copy);
            }
            5 => {
                words.drain(statement(&words, at));
            }
            6 => {
                let to = statement(&words, at).start;
                words.insert(to, NEUTRAL[rng.below(NEUTRAL.len())]);
            }
            7 | 8 => {
                let alike: Vec<_> = (0..words.len())
                    .filter(|&i| CLASSES.iter().any(|c| c.contains(&words[i].trim_start())))
                    .collect();
                if alike.is_empty() {
                    continue;
                }
                let i = alike[rng.below(alike.len())];
                let old = words[i].trim_start();
                let class = CLASSES.iter().find(|c| c.contains(&old)).unwrap();
                let new = class[rng.below(class.len())];
                if let Some(donor) = donors.iter().find(|d| d.trim_start() == new) {
                    words[i] = donor;
                }
            }
            // Numbers are jump targets, slots and constants.
            _ => {
                let numbers: Vec<_> = (0..words.len())
                    .filter(|&i| {
                        words[i]
                            .trim_start()
                            .starts_with(|c: char| c.is_ascii_digit())
                    })
                    .collect();
                if !numbers.is_empty() {
                    words[numbers[rng.below(numbers.len())]] = [
                        " 0",
                        " 1",
                        " 2",
                        " 3",
                        " 7",
                        " 255",
                        " 65535",
                        " 65536",
                        " 9223372036854775807",
                        " 99999999999999999999",
                    ][rng.below(10)];
                }
            }
        }
    }
    words.concat()
}

#[test]
fn changed_assembly() {
    let mut registry = components();
    registry
        .register_host_event(HostEvent {
            id: event_id("example/events", "Ready"),
            alias: "example/events".into(),
            name: "Ready".into(),
            args: vec![Type::Int],
        })
        .unwrap();
    let sources = assembly_corpus();
    let valid = sources
        .iter()
        .filter(|s| assemble(&words(s).concat(), &registry).is_ok())
        .count();
    assert!(valid >= 5, "only {valid} of the programs still assemble");
    let donors: Vec<String> = sources
        .iter()
        .flat_map(|s| words(s))
        .map(|word| format!(" {}", word.trim_start()))
        .collect();
    drive(|seed| {
        let mut rng = Rng(seed);
        let source = &sources[rng.below(sources.len())];
        let source = change_text(&mut rng, source, &donors);
        let Ok(module) = assemble(&source, &registry) else {
            return false;
        };
        verifier::verify(&module).expect("the assembler returns verified modules");
        let bytes = binary::encode(&module).expect("a verified module encodes");
        assert_eq!(binary::decode(&bytes).expect("and decodes"), module);
        run(&mut rng, &module, &bytes, &registry);
        true
    });
}
