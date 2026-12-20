//! The layout of a program must not matter, and `fmt` must never change its meaning.
//!
//! The programs under `examples/` and `tests/fixtures/` and a few written here are
//! laid out differently, get comments inserted and single tokens changed. Then:
//! `fmt` changes white space only, a second run changes nothing, a valid program
//! compiles to the same bytes, and no input makes the compiler panic.
//!
//! NEXA_FUZZ_SEED is the first seed and NEXA_FUZZ_CASES the number of cases.
use nexa::{binary, contracts::Registry, verifier};
use nexa_compiler::compiler::{self, formatter};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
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
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

/// Programs that use what the examples use rarely.
const EXTRA: [&str; 4] = [
    r#"#define DEBUG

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

const int LIMIT = 3;

fn Point::Area(self) int {
	return self.x * self.y;
}

fn Sum[T numeric](T a, T b) T {
	return a + b;
}

fn Both() (int, string) {
	return 1, "a";
}

fn Main() {
	int total = 0;
	int[] xs = int[]{1, 2, 3};
	int[2] pair = int[2]{4, 5};
	map[string, int] m = map[string, int]{"a": 1, "b": 2};
	Point p = Point{x: 1, y: -2};
	Box[int] b = Box[int]{7};
	Color c = Color::Green;
	?int maybe = none(int);
	int n, string s = Both();
	for int i = 0; i < LIMIT; i++ {
		if i == 1 {
			continue;
		}
		total = total + Sum[int](i, p.Area());
	}
	for int i, int v = range xs {
		total = total + i * v - (-v);
	}
	for string k = range m {
		delete(m, k);
	}
	switch c {
	case Color::Red:
		total = 0;
	case Color::Green:
		total = total % 7;
	default:
		break;
	}
	if !(total > 0 && total < 100 || len(xs[1:]) == 0) {
		total--;
	} else {
		string text = "multi
 line \" { } /** no comment **/
end";
		total = total + len(text);
	}
#ifdef DEBUG
	total = total + 1;
#else
	total = total - 1;
#end
}
"#,
    r#"#registry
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

	timer every 10 {
		hits++;
	}

	fn pick() {
		hits++;
		emit picked(hits);
	}

	viewnml {
		<column>
			<text>row {id}: {hits} -> done</text>
			<text text="a > b
  c"/>
			<button text="pick" on:click={pick}/>
		</column>
	}
}

component Main() {
	state int[] items = int[]{1, 2};
	state int last = 0;
	computed twice = last * 2;

	fn got(int value) {
		last = value;
	}

	viewnml {
		<column>
			<if when={len(items) > 1}>
				<for each={items} as="item" key={item}>
					<Row id={item} on:picked={got}/>
				</for>
				<else><text text="none"/></else>
			</if>
			<text>{last}/{twice} is
 the "result"</text>
		</column>
	}
}
"#,
    r#"event Tick(int n);

struct Probe {
	int value;
	event Changed(int value);
}

fn Probe::Set(self, int n) {
	self.value = n;
	emit self.Changed(n);
}

state int seen = 0;
persist int kept = 0;

onevent Tick(int n) {
	seen = n;
}

async fn Later(int n) int {
	return n + 1;
}

export async fn Run() int {
	Probe p;
	onevent p.Changed(int v) {
		kept = v;
	}
	p.Set(2);
	int got = await Later(seen);
	emit Tick(got);
	return got;
}

fn Main() {}
"#,
    r#"import "library/math" as math;

fn Main() {
	int x = math::Clamp(1, 2, 3); int y = x;
	x++; y--;
}
"#,
];

fn read_sources(dir: &Path, out: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            read_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "nxsh" || e == "nxpp") {
            out.push(std::fs::read_to_string(&path).unwrap());
        }
    }
}

struct Corpus {
    source: String,
    /// The bytes of the program, if it compiles without libraries.
    bytes: Option<Vec<u8>>,
}

fn corpus() -> Vec<Corpus> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = vec![];
    read_sources(&root.join("examples"), &mut sources);
    read_sources(&root.join("tests/fixtures"), &mut sources);
    sources.extend(EXTRA.map(String::from));
    sources
        .into_iter()
        .map(|source| {
            let source = formatter::format(&source).expect("a source of the corpus");
            let bytes = compile(&source).ok();
            Corpus { source, bytes }
        })
        .collect()
}

fn compile(source: &str) -> Result<Vec<u8>, String> {
    let registry: Registry = nexa::contracts::parse(include_str!("fixtures/ui.rows"))?;
    let module = compiler::compile_with_registry(&[source], false, &[], &registry)?;
    binary::encode(&module)
}

/// A piece of source and the white space in front of it.
#[derive(Clone)]
struct Token {
    space: String,
    text: String,
    /// Its place must not change: directives, markup, foreign or host text.
    fixed: bool,
}

const OPERATORS: [&str; 12] = [
    "...", "::", ":=", "==", "!=", "<=", ">=", "&&", "||", "++", "--", "->",
];

fn lex(source: &str) -> (Vec<Token>, String) {
    let mut tokens = vec![];
    let mut space = String::new();
    let mut i = 0;
    while i < source.len() {
        let tail = &source[i..];
        let c = tail.chars().next().unwrap();
        if c.is_whitespace() {
            space.push(c);
            i += c.len_utf8();
            continue;
        }
        let length = if tail.starts_with("@use") {
            4
        } else if let Some(body) = tail.strip_prefix("/**") {
            body.find("**/").map_or(tail.len(), |n| n + 6)
        } else if c == '"' {
            let mut escaped = false;
            tail.char_indices()
                .skip(1)
                .find(|&(_, c)| {
                    let end = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    end
                })
                .map_or(tail.len(), |(n, _)| n + 1)
        } else if c.is_ascii_alphanumeric() || c == '_' {
            // A number keeps its fraction: `42.5` is one token.
            let bytes = tail.as_bytes();
            let mut end = 1;
            while bytes.get(end).is_some_and(|&b| {
                b.is_ascii_alphanumeric()
                    || b == b'_'
                    || c.is_ascii_digit()
                        && b == b'.'
                        && bytes.get(end + 1).is_some_and(u8::is_ascii_digit)
            }) {
                end += 1;
            }
            end
        } else {
            OPERATORS
                .iter()
                .find(|o| tail.starts_with(**o))
                .map_or(c.len_utf8(), |o| o.len())
        };
        tokens.push(Token {
            space: std::mem::take(&mut space),
            text: tail[..length].into(),
            fixed: false,
        });
        i += length;
    }
    (tokens, space)
}

/// Marks what a different layout must leave alone.
fn protect(tokens: &mut [Token]) {
    let mut line: Vec<usize> = vec![];
    // Indentation of an open view, and whether a host or foreign block is open.
    let mut view: Option<usize> = None;
    let mut block = false;
    let mut lines = vec![];
    for (i, token) in tokens.iter().enumerate() {
        if (i == 0 || token.space.contains('\n')) && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        line.push(i);
    }
    lines.push(line);
    for line in lines {
        let Some(&first) = line.first() else { continue };
        let indent = tokens[first].space.rsplit('\n').next().unwrap_or("").len();
        let directive = tokens[first].text == "#";
        let name = line.get(1).map(|&i| tokens[i].text.clone());
        let name = name.as_deref();
        if directive
            && matches!(
                name,
                Some("registry" | "opcode" | "scriptrun" | "vmrun" | "embed")
            )
        {
            block = true;
        }
        let closes_view = view == Some(indent) && tokens[first].text == "}";
        if closes_view {
            view = None;
        }
        if directive || block || view.is_some() {
            for &i in &line {
                tokens[i].fixed = true;
            }
            // The line break after a directive ends it.
            if let Some(token) = tokens.get_mut(line[line.len() - 1] + 1) {
                token.fixed = true;
            }
        }
        if directive && name == Some("end") {
            block = false;
        }
        let words: Vec<_> = line.iter().map(|&i| tokens[i].text.as_str()).collect();
        if words == ["viewnml", "{"] {
            view = Some(indent);
        }
    }
}

fn join(tokens: &[Token], end: &str) -> String {
    let mut out = String::new();
    for token in tokens {
        out.push_str(&token.space);
        out.push_str(&token.text);
    }
    out.push_str(end);
    out
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '"'
}

/// White space between two tokens may go if they cannot grow together.
fn may_touch(a: &str, b: &str) -> bool {
    let single = |s: &str| matches!(s, "(" | ")" | "{" | "}" | "[" | "]" | ";" | ",");
    (single(a) || single(b))
        && !(a.ends_with('/') && b.starts_with('*'))
        && !(a.chars().all(word) && b.chars().all(word))
}

fn relayout(rng: &mut Rng, tokens: &mut [Token]) {
    let share = 1 + rng.below(40);
    for i in 1..tokens.len() {
        if tokens[i].fixed || tokens[i - 1].fixed || !rng.chance(share) {
            continue;
        }
        let choices = [" ", "   ", "\t", "\n", "\n\n", "\n\t\t\t", " \n", ""];
        let mut space = choices[rng.below(choices.len())];
        // `fmt` wants a brace on the line of its header, or alone on the next one;
        // see `braces_on_their_own_line`.
        if tokens[i].text == "{" || tokens[i - 1].text == "{" && tokens[i].text == "}" {
            space = " ";
        }
        if space.is_empty() && !may_touch(&tokens[i - 1].text, &tokens[i].text) {
            space = " ";
        }
        tokens[i].space = space.into();
    }
}

/// Moves the brace that ends a line onto the next one.
fn braces_on_their_own_line(rng: &mut Rng, tokens: &mut [Token]) {
    for i in 1..tokens.len() {
        let ends_line = tokens.get(i + 1).is_none_or(|t| t.space.contains('\n'));
        if tokens[i].text == "{" && ends_line && !tokens[i].fixed && rng.chance(70) {
            tokens[i].space = "\n".into();
        }
    }
}

/// Inserts comments. Returns how many.
fn comment(rng: &mut Rng, tokens: &mut Vec<Token>) -> usize {
    let count = 1 + rng.below(4);
    let mut inserted = 0;
    for n in 0..count {
        if tokens.len() < 2 {
            break;
        }
        let at = 1 + rng.below(tokens.len() - 1);
        if tokens[at].fixed || tokens[at - 1].fixed {
            continue;
        }
        let before = ["", " ", "\n", "\n\t"][rng.below(4)];
        let text = ["", " note ", " { ", " \" ", " // ", "\n", " } else { "][rng.below(7)];
        tokens.insert(
            at,
            Token {
                space: if before.is_empty() { " " } else { before }.into(),
                text: format!("/**c{n}{text}**/"),
                fixed: false,
            },
        );
        if tokens[at + 1].space.is_empty() {
            tokens[at + 1].space = " ".into();
        }
        inserted += 1;
    }
    inserted
}

const VOCABULARY: [&str; 48] = [
    "(", ")", "{", "}", "[", "]", ";", ",", ".", ":", "::", "=", "+", "-", "*", "/", "%", "!", "<",
    ">", "==", "&&", "++", "--", "?", "...", "->", "@", "#", "\"", "/**", "**/", "if", "else",
    "for", "switch", "case", "return", "fn", "struct", "state", "int", "map", "range", "await",
    "emit", "viewnml", "0",
];

fn mutate(rng: &mut Rng, tokens: &mut Vec<Token>) {
    for _ in 0..1 + rng.below(3) {
        if tokens.len() < 2 {
            return;
        }
        let at = rng.below(tokens.len());
        match rng.below(6) {
            0 => {
                tokens.remove(at);
            }
            1 => {
                let copy = tokens[at].clone();
                tokens.insert(at, copy);
            }
            2 => {
                let other = rng.below(tokens.len());
                let text = tokens[other].text.clone();
                tokens[other].text = std::mem::replace(&mut tokens[at].text, text);
            }
            3 => tokens[at].text = VOCABULARY[rng.below(VOCABULARY.len())].into(),
            4 => {
                let token = Token {
                    space: [" ", "", "\n"][rng.below(3)].into(),
                    text: VOCABULARY[rng.below(VOCABULARY.len())].into(),
                    fixed: false,
                };
                tokens.insert(at, token);
            }
            _ => {
                // A run of tokens, as after a careless paste.
                let end = (at + 1 + rng.below(12)).min(tokens.len());
                let run = tokens[at..end].to_vec();
                if rng.chance(50) {
                    tokens.drain(at..end);
                } else {
                    let to = rng.below(tokens.len());
                    tokens.splice(to..to, run);
                }
            }
        }
    }
}

/// The tokens `fmt` must keep: comments may lose white space at line ends.
fn meaning(source: &str) -> Vec<String> {
    lex(source)
        .0
        .into_iter()
        .map(|t| {
            if t.text.starts_with("/**") {
                t.text.split_whitespace().collect()
            } else {
                t.text
            }
        })
        .collect()
}

/// Host declarations have no strings. A quote there opens none for `fmt`, but would
/// for the tokens compared below.
fn quote_in_a_declaration(input: &str) -> bool {
    let mut block = false;
    input.lines().any(|line| {
        let line = line.trim();
        block |= line == "#registry" || line == "#opcode";
        let declaration = block || line.starts_with('#');
        block &= !line.starts_with("#end");
        declaration && line.matches('"').count() % 2 == 1
    })
}

/// What holds for every input that `fmt` accepts.
fn check_format(input: &str) -> Result<Option<String>, String> {
    let Ok(output) = formatter::format(input) else {
        return Ok(None);
    };
    // Quotes in the text of a view are no strings; the tokens here cannot tell.
    let markup_quote = lex(input)
        .0
        .iter()
        .any(|t| t.text.starts_with('"') && t.text.contains('\n') && t.text.contains('<'));
    if quote_in_a_declaration(input) || markup_quote {
        return Ok(None);
    }
    let (before, after) = (meaning(input), meaning(&output));
    if before != after {
        let at = before
            .iter()
            .zip(&after)
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| before.len().min(after.len()));
        return Err(format!(
            "fmt changes the source: {:?} becomes {:?}\n--- input:\n{input}\n--- output:\n{output}",
            before.get(at),
            after.get(at)
        ));
    }
    match formatter::format(&output) {
        Ok(again) if again == output => Ok(Some(output)),
        again => Err(format!(
            "a second fmt is not the same: {again:?}\n--- input:\n{input}\n--- output:\n{output}"
        )),
    }
}

fn case(corpus: &[Corpus], seed: u64) -> Result<(), String> {
    let mut rng = Rng(seed);
    let program = &corpus[rng.below(corpus.len())];
    let (mut tokens, end) = lex(&program.source);
    protect(&mut tokens);
    let kind = rng.below(3);
    let mut comments = 0;
    match kind {
        0 if rng.chance(75) => relayout(&mut rng, &mut tokens),
        0 => braces_on_their_own_line(&mut rng, &mut tokens),
        1 => {
            comments = comment(&mut rng, &mut tokens);
            if rng.chance(50) {
                relayout(&mut rng, &mut tokens);
            }
        }
        _ => {
            mutate(&mut rng, &mut tokens);
            if rng.chance(30) {
                relayout(&mut rng, &mut tokens);
            }
        }
    }
    let input = join(&tokens, &end);
    let output = check_format(&input)?;
    if kind == 2 {
        if let Some(output) = output {
            if let Ok(bytes) = compile(&output) {
                let module = binary::decode(&bytes)?;
                verifier::verify(&module)
                    .map_err(|e| format!("verifier rejects: {e}\n{output}"))?;
            }
        }
        return Ok(());
    }
    // Only the layout and comments differ: the program must stay what it was.
    let Some(bytes) = &program.bytes else {
        return Ok(());
    };
    let Some(output) = output else {
        return Err(format!(
            "fmt rejects a valid program: {:?}\n--- input:\n{input}",
            formatter::format(&input)
        ));
    };
    let found = output.matches("/**c").count();
    if found < comments {
        return Err(format!("a comment is lost\n--- input:\n{input}"));
    }
    match compile(&output) {
        Ok(new) if new == *bytes => Ok(()),
        Ok(_) => Err(format!(
            "a different layout gives different bytes\n--- input:\n{input}\n--- output:\n{output}"
        )),
        Err(e) => Err(format!(
            "a different layout does not compile: {e}\n--- input:\n{input}\n--- output:\n{output}"
        )),
    }
}

#[test]
fn layout_comments_and_mutations() {
    let number = |name: &str, default| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(default)
    };
    let first = number("NEXA_FUZZ_SEED", 1);
    let cases = number("NEXA_FUZZ_CASES", 3000).clamp(1, 100_000_000);
    let corpus = corpus();
    let compiled = corpus.iter().filter(|c| c.bytes.is_some()).count();
    println!("{} sources, {compiled} of them compile alone", corpus.len());
    let next = AtomicU64::new(0);
    let failures = Mutex::new(Vec::<(String, u64, String)>::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= cases {
                    return;
                }
                let seed = first.wrapping_add(index);
                let result = catch_unwind(AssertUnwindSafe(|| case(&corpus, seed)));
                let error = match result {
                    Ok(Ok(())) => continue,
                    Ok(Err(error)) => error,
                    Err(panic) => format!(
                        "panic: {}",
                        panic
                            .downcast_ref::<String>()
                            .map(String::as_str)
                            .or_else(|| panic.downcast_ref::<&str>().copied())
                            .unwrap_or("?")
                    ),
                };
                // One report for every kind of failure is enough.
                let kind: String = error
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(60)
                    .collect();
                let mut failures = failures.lock().unwrap();
                if failures.len() < 8 && !failures.iter().any(|f| f.0 == kind) {
                    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/fuzz-failures");
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::fs::write(dir.join(format!("syntax-{seed}.txt")), &error);
                    failures.push((kind, seed, error));
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    let report: Vec<String> = failures
        .iter()
        .map(|(_, seed, error)| {
            let head: String = error
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(300)
                .collect();
            format!("NEXA_FUZZ_SEED={seed} NEXA_FUZZ_CASES=1\n{head}")
        })
        .collect();
    println!("{cases} cases from seed {first}");
    assert!(
        failures.is_empty(),
        "{} kinds of failure, see target/fuzz-failures/\n{}",
        failures.len(),
        report.join("\n")
    );
}
