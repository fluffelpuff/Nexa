//! Grammar-based differential fuzzing of the compiler and the VM.
//!
//! Random well-typed programs are generated together with a small reference
//! evaluator written here. Four kinds are NX++: single expressions, function bodies
//! with control flow, declarations (methods, interfaces, generics, recursion) and
//! calls on persistent state. A program must behave like the reference when it runs;
//! an expression also as a constant and after harmless rewrites. A program with one
//! broken rule must be rejected. Events and `async` tasks, timers and components
//! are in tests/grammar_fuzz/.
//!
//! Runs are reproducible. NEXA_FUZZ_SEED is the first seed and NEXA_FUZZ_CASES the
//! number of cases; a failure names the seed that reproduces it alone.
//! NEXA_FUZZ_WASM=DIR also writes the programs for tools/fuzz_wasm.mjs.
use nexa::{
    binary,
    contracts::{Id, Registry},
    linker, verifier,
    vm::{Limits, Vm},
    FloatWidth, Language, Type, Value,
};
use nexa_compiler::compiler::{self, formatter};
use std::{
    collections::{BTreeMap, BTreeSet},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

/// Deterministic splitmix64 generator; not suitable for cryptography.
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

    fn pick<T: Clone>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())].clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Int,
    Byte,
    Bool,
    F64,
    F32,
    Str,
    Color,
}

const TYPES: [Ty; 7] = [
    Ty::Int,
    Ty::Byte,
    Ty::Bool,
    Ty::F64,
    Ty::F32,
    Ty::Str,
    Ty::Color,
];
const KEY_TYPES: [Ty; 4] = [Ty::Int, Ty::Byte, Ty::Bool, Ty::Str];
const NUMBERS: [Ty; 4] = [Ty::Int, Ty::Byte, Ty::F64, Ty::F32];

impl Ty {
    fn name(self) -> &'static str {
        match self {
            Ty::Int => "int",
            Ty::Byte => "byte",
            Ty::Bool => "bool",
            Ty::F64 => "float64",
            Ty::F32 => "float32",
            Ty::Str => "string",
            Ty::Color => "Color",
        }
    }
}

/// A value of the reference evaluator.
#[derive(Clone, Debug, PartialEq)]
enum V {
    Int(i64),
    Byte(u8),
    Bool(bool),
    F64(f64),
    F32(f32),
    Str(&'static str),
    Color(u8),
}

const INTS: [i64; 22] = [
    0,
    1,
    2,
    3,
    5,
    7,
    10,
    100,
    127,
    128,
    255,
    256,
    1000,
    -1,
    -2,
    -128,
    -256,
    1 << 31,
    1 << 53,
    (1 << 53) + 1,
    i64::MAX,
    i64::MIN,
];
const F64S: [f64; 15] = [
    0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 1.5, 2.25, 100.0, 255.0, 256.0, 1e10, 1e-10, 9.3e18, 1e300,
];
const F32S: [f32; 13] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.5,
    -0.5,
    1.5,
    2.25,
    100.0,
    255.0,
    256.0,
    16_777_218.0,
    3e38,
];
const STRINGS: [&str; 7] = ["", "a", "ab", "é", "q\"q", "back\\slash", "line\ntab\t"];

impl V {
    fn ty(&self) -> Ty {
        match self {
            V::Int(_) => Ty::Int,
            V::Byte(_) => Ty::Byte,
            V::Bool(_) => Ty::Bool,
            V::F64(_) => Ty::F64,
            V::F32(_) => Ty::F32,
            V::Str(_) => Ty::Str,
            V::Color(_) => Ty::Color,
        }
    }

    /// A value that rarely overflows or divides by zero, for longer programs.
    fn mild(ty: Ty, rng: &mut Rng) -> V {
        match ty {
            Ty::Int => V::Int(1 + rng.below(9) as i64),
            Ty::Byte => V::Byte(1 + rng.below(4) as u8),
            Ty::F64 => V::F64(rng.pick(&[0.5, 1.0, 1.5, 2.25, 100.0])),
            Ty::F32 => V::F32(rng.pick(&[0.5, 1.0, 1.5, 2.25, 100.0])),
            _ => V::random(ty, rng),
        }
    }

    fn random(ty: Ty, rng: &mut Rng) -> V {
        match ty {
            Ty::Int if rng.chance(70) => V::Int(rng.below(12) as i64 - 3),
            Ty::Int => V::Int(rng.pick(&INTS)),
            Ty::Byte if rng.chance(60) => V::Byte(rng.below(10) as u8),
            Ty::Byte => V::Byte(rng.pick(&[0, 1, 127, 128, 254, 255])),
            Ty::Bool => V::Bool(rng.chance(50)),
            Ty::F64 => V::F64(rng.pick(&F64S)),
            Ty::F32 => V::F32(rng.pick(&F32S)),
            Ty::Str => V::Str(rng.pick(&STRINGS)),
            Ty::Color => V::Color(rng.pick(&[1, 2, 7])),
        }
    }

    /// Source text that has this value and type wherever it stands.
    fn literal(&self) -> String {
        match self {
            V::Int(n) => n.to_string(),
            V::Byte(n) => format!("byte({n})"),
            V::Bool(b) => b.to_string(),
            V::F64(x) => format!("{x:?}"),
            V::F32(x) => format!("float32({x:?})"),
            V::Str(s) => {
                let escaped = s
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', "\\n")
                    .replace('\t', "\\t");
                format!("\"{escaped}\"")
            }
            V::Color(1) => "Color::Red".into(),
            V::Color(2) => "Color::Green".into(),
            V::Color(_) => "Color::Blue".into(),
        }
    }

    /// Text after `T name =`: whole numbers may be written as integer literals.
    fn initializer(&self, rng: &mut Rng) -> String {
        let whole =
            |x: f64| x.fract() == 0.0 && x.abs() < 1e15 && !(x == 0.0 && x.is_sign_negative());
        match self {
            V::Byte(n) if rng.chance(50) => n.to_string(),
            V::F64(x) if whole(*x) && rng.chance(50) => (*x as i64).to_string(),
            V::F32(x) if whole(f64::from(*x)) && rng.chance(50) => (*x as i64).to_string(),
            V::F32(x) => format!("{x:?}"),
            other => other.literal(),
        }
    }
}

/// An expression tree. The last four forms only occur in statement programs.
#[derive(Clone, Debug)]
enum E {
    Lit(V),
    Var(Ty, usize),
    Neg(Box<E>),
    Not(Box<E>),
    Bin(&'static str, Box<E>, Box<E>),
    Conv(Ty, Box<E>),
    Index(Vec<E>, Box<E>),
    Len(Vec<E>),
    MapGet(Vec<(E, E)>, Box<E>, Box<E>),
    Field(Box<E>, Box<E>, bool),
    Same(Box<E>),
    Counter(usize),
    XsLen,
    XsGet(Box<E>),
    MapOr(Box<E>, Box<E>),
}

/// Variables, the array `xs`, the map `m`, the sum `total` and the loop counters.
#[derive(Clone, Default)]
struct Env {
    vars: Vec<V>,
    xs: Vec<i64>,
    m: BTreeMap<i64, i64>,
    total: i64,
    counters: Vec<i64>,
    emitted: Vec<Raised>,
}

fn precedence(op: &str) -> u8 {
    match op {
        "||" => 1,
        "&&" => 2,
        "==" | "!=" => 3,
        "<" | "<=" | ">" | ">=" => 4,
        "+" | "-" => 5,
        _ => 6,
    }
}

fn arithmetic(op: &str, a: V, b: V) -> Result<V, ()> {
    let float = |x: f64, y: f64| match op {
        "+" => Ok(x + y),
        "-" => Ok(x - y),
        "*" => Ok(x * y),
        _ if y == 0.0 => Err(()),
        "/" => Ok(x / y),
        _ => Ok(x % y),
    };
    match (a, b) {
        (V::Int(x), V::Int(y)) => match op {
            "+" => x.checked_add(y),
            "-" => x.checked_sub(y),
            "*" => x.checked_mul(y),
            "/" => x.checked_div(y),
            _ => x.checked_rem(y),
        }
        .map(V::Int)
        .ok_or(()),
        (V::Byte(x), V::Byte(y)) => match op {
            "+" => x.checked_add(y),
            "-" => x.checked_sub(y),
            "*" => x.checked_mul(y),
            "/" => x.checked_div(y),
            _ => x.checked_rem(y),
        }
        .map(V::Byte)
        .ok_or(()),
        (V::F64(x), V::F64(y)) => {
            let n = float(x, y)?;
            n.is_finite().then_some(V::F64(n)).ok_or(())
        }
        (V::F32(x), V::F32(y)) => {
            let n = match op {
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                _ if y == 0.0 => return Err(()),
                "/" => x / y,
                _ => x % y,
            };
            n.is_finite().then_some(V::F32(n)).ok_or(())
        }
        _ => unreachable!("generator mixes types"),
    }
}

fn convert(to: Ty, v: V) -> Result<V, ()> {
    let number = match v {
        V::Int(n) => return integer(to, n),
        V::Byte(n) => return integer(to, i64::from(n)),
        V::Color(n) => return integer(to, i64::from(n)),
        V::F64(x) => x,
        V::F32(x) => f64::from(x),
        _ => unreachable!("generator converts numbers only"),
    };
    match to {
        Ty::Int => (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0)
            .contains(&number)
            .then_some(V::Int(number as i64))
            .ok_or(()),
        Ty::Byte => (0.0..256.0)
            .contains(&number)
            .then_some(V::Byte(number as u8))
            .ok_or(()),
        Ty::F64 => Ok(V::F64(number)),
        Ty::F32 => {
            let n = number as f32;
            n.is_finite().then_some(V::F32(n)).ok_or(())
        }
        _ => unreachable!("no float conversion to this type"),
    }
}

fn integer(to: Ty, n: i64) -> Result<V, ()> {
    match to {
        Ty::Int => Ok(V::Int(n)),
        Ty::Byte => u8::try_from(n).map(V::Byte).map_err(|_| ()),
        Ty::F64 => Ok(V::F64(n as f64)),
        Ty::F32 => Ok(V::F32(n as f32)),
        Ty::Color => matches!(n, 1 | 2 | 7).then(|| V::Color(n as u8)).ok_or(()),
        _ => unreachable!("no integer conversion to this type"),
    }
}

fn int(v: V) -> i64 {
    match v {
        V::Int(n) => n,
        _ => unreachable!("generator expects int"),
    }
}

impl E {
    fn ty(&self) -> Ty {
        match self {
            E::Lit(v) => v.ty(),
            E::Var(t, _) | E::Conv(t, _) => *t,
            E::Neg(a) | E::Same(a) => a.ty(),
            E::Not(_) => Ty::Bool,
            E::Bin(op, a, _) if precedence(op) >= 5 => a.ty(),
            E::Bin(..) => Ty::Bool,
            E::Index(items, _) => items[0].ty(),
            E::MapGet(_, _, fallback) => fallback.ty(),
            E::Field(a, b, second) => {
                if *second {
                    b.ty()
                } else {
                    a.ty()
                }
            }
            E::Len(_) | E::Counter(_) | E::XsLen | E::XsGet(_) | E::MapOr(..) => Ty::Int,
        }
    }

    fn eval(&self, env: &Env) -> Result<V, ()> {
        Ok(match self {
            E::Lit(v) => v.clone(),
            E::Var(_, i) => env.vars[*i].clone(),
            E::Neg(a) => match a.eval(env)? {
                V::Int(n) => V::Int(n.checked_neg().ok_or(())?),
                V::F64(x) => V::F64(-x),
                V::F32(x) => V::F32(-x),
                _ => unreachable!("generator negates numbers only"),
            },
            E::Not(a) => V::Bool(a.eval(env)? == V::Bool(false)),
            E::Bin("&&", a, b) => match a.eval(env)? {
                V::Bool(false) => V::Bool(false),
                _ => b.eval(env)?,
            },
            E::Bin("||", a, b) => match a.eval(env)? {
                V::Bool(true) => V::Bool(true),
                _ => b.eval(env)?,
            },
            E::Bin(op, a, b) => {
                let (a, b) = (a.eval(env)?, b.eval(env)?);
                let less = |a: &V, b: &V| match (a, b) {
                    (V::Int(x), V::Int(y)) => x < y,
                    (V::Byte(x), V::Byte(y)) => x < y,
                    (V::F64(x), V::F64(y)) => x < y,
                    (V::F32(x), V::F32(y)) => x < y,
                    _ => unreachable!("generator orders numbers only"),
                };
                match *op {
                    "==" => V::Bool(a == b),
                    "!=" => V::Bool(a != b),
                    "<" => V::Bool(less(&a, &b)),
                    ">" => V::Bool(less(&b, &a)),
                    "<=" => V::Bool(!less(&b, &a)),
                    ">=" => V::Bool(!less(&a, &b)),
                    _ => arithmetic(op, a, b)?,
                }
            }
            E::Conv(t, a) => convert(*t, a.eval(env)?)?,
            E::Index(items, at) => {
                let values = items
                    .iter()
                    .map(|e| e.eval(env))
                    .collect::<Result<Vec<_>, _>>()?;
                let at = int(at.eval(env)?);
                values
                    .get(usize::try_from(at).map_err(|_| ())?)
                    .cloned()
                    .ok_or(())?
            }
            E::Len(items) => {
                for item in items {
                    item.eval(env)?;
                }
                V::Int(items.len() as i64)
            }
            E::MapGet(pairs, key, fallback) => {
                let mut entries: Vec<(V, V)> = vec![];
                for (k, v) in pairs {
                    entries.push((k.eval(env)?, v.eval(env)?));
                }
                for (i, (k, _)) in entries.iter().enumerate() {
                    if entries[..i].iter().any(|(other, _)| other == k) {
                        return Err(());
                    }
                }
                let key = key.eval(env)?;
                let fallback = fallback.eval(env)?;
                entries
                    .into_iter()
                    .find(|(k, _)| *k == key)
                    .map_or(fallback, |(_, v)| v)
            }
            E::Field(a, b, second) => {
                let (a, b) = (a.eval(env)?, b.eval(env)?);
                if *second {
                    b
                } else {
                    a
                }
            }
            E::Same(a) => a.eval(env)?,
            E::Counter(i) => V::Int(env.counters[*i]),
            E::XsLen => V::Int(env.xs.len() as i64),
            E::XsGet(at) => {
                let at = int(at.eval(env)?);
                V::Int(*env.xs.get(usize::try_from(at).map_err(|_| ())?).ok_or(())?)
            }
            E::MapOr(key, fallback) => {
                let key = int(key.eval(env)?);
                let fallback = int(fallback.eval(env)?);
                V::Int(env.m.get(&key).copied().unwrap_or(fallback))
            }
        })
    }

    /// Source text with as few parentheses as `min`, the required binding, allows.
    fn emit(&self, min: u8) -> String {
        let list = |items: &[E]| {
            items
                .iter()
                .map(|e| e.emit(0))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match self {
            E::Lit(v) => v.literal(),
            E::Var(_, i) => format!("v{i}"),
            E::Neg(a) | E::Not(a) => {
                let sign = if matches!(self, E::Neg(_)) { "-" } else { "!" };
                let operand = a.emit(7);
                let gap = if operand.starts_with('-') { " " } else { "" };
                format!("{sign}{gap}{operand}")
            }
            E::Bin(op, a, b) => {
                let level = precedence(op);
                let text = format!("{} {op} {}", a.emit(level), b.emit(level + 1));
                if level < min {
                    format!("({text})")
                } else {
                    text
                }
            }
            E::Conv(t, a) => format!("{}({})", t.name(), a.emit(0)),
            E::Index(items, at) => {
                format!("{}[]{{{}}}[{}]", self.ty().name(), list(items), at.emit(0))
            }
            E::Len(items) => format!("len({}[]{{{}}})", items[0].ty().name(), list(items)),
            E::MapGet(pairs, key, fallback) => {
                let body = pairs
                    .iter()
                    .map(|(k, v)| format!("{}: {}", k.emit(0), v.emit(0)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "unwrapOr(map[{}, {}]{{{body}}}[{}], {})",
                    key.ty().name(),
                    fallback.ty().name(),
                    key.emit(0),
                    fallback.emit(0)
                )
            }
            E::Field(a, b, second) => format!(
                "Pair[{}, {}]{{first: {}, second: {}}}.{}",
                a.ty().name(),
                b.ty().name(),
                a.emit(0),
                b.emit(0),
                if *second { "second" } else { "first" }
            ),
            E::Same(a) => format!("Same[{}]({})", a.ty().name(), a.emit(0)),
            E::Counter(i) => format!("i{i}"),
            E::XsLen => "len(xs)".into(),
            E::XsGet(at) => format!("xs[{}]", at.emit(0)),
            E::MapOr(key, fallback) => {
                format!("unwrapOr(m[{}], {})", key.emit(0), fallback.emit(0))
            }
        }
    }

    fn kids(&self) -> Vec<&E> {
        match self {
            E::Neg(a) | E::Not(a) | E::Conv(_, a) | E::Same(a) | E::XsGet(a) => vec![a],
            E::Bin(_, a, b) | E::Field(a, b, _) | E::MapOr(a, b) => vec![a, b],
            E::Index(items, at) => items.iter().chain([at.as_ref()]).collect(),
            E::Len(items) => items.iter().collect(),
            E::MapGet(pairs, key, fallback) => pairs
                .iter()
                .flat_map(|(k, v)| [k, v])
                .chain([key.as_ref(), fallback.as_ref()])
                .collect(),
            _ => vec![],
        }
    }

    fn kids_mut(&mut self) -> Vec<&mut E> {
        match self {
            E::Neg(a) | E::Not(a) | E::Conv(_, a) | E::Same(a) | E::XsGet(a) => vec![a],
            E::Bin(_, a, b) | E::Field(a, b, _) | E::MapOr(a, b) => vec![a, b],
            E::Index(items, at) => items.iter_mut().chain([at.as_mut()]).collect(),
            E::Len(items) => items.iter_mut().collect(),
            E::MapGet(pairs, key, fallback) => pairs
                .iter_mut()
                .flat_map(|(k, v)| [k, v])
                .chain([key.as_mut(), fallback.as_mut()])
                .collect(),
            _ => vec![],
        }
    }

    /// `float32(1e300)` is a literal that does not fit, not a conversion.
    fn has_oversized_literal(&self) -> bool {
        let direct = match self {
            E::Conv(Ty::F32, a) => match a.as_ref() {
                E::Lit(V::F64(x)) => (*x as f32).is_infinite(),
                E::Neg(b) => matches!(b.as_ref(), E::Lit(V::F64(x)) if (*x as f32).is_infinite()),
                _ => false,
            },
            _ => false,
        };
        direct || self.kids().iter().any(|k| k.has_oversized_literal())
    }

    /// Whether the constant evaluator supports every form in the tree.
    fn is_constant(&self) -> bool {
        matches!(
            self,
            E::Lit(_) | E::Var(..) | E::Neg(_) | E::Not(_) | E::Bin(..) | E::Conv(..)
        ) && self.kids().iter().all(|k| k.is_constant())
    }
}

struct Gen<'a> {
    rng: &'a mut Rng,
    vars: &'a [V],
    /// Statement programs also read `xs`, `m` and the loop counters.
    state: bool,
    counters: usize,
    /// Constant expressions use only forms the constant evaluator supports.
    constant: bool,
    /// Small values, so that longer programs mostly run to their end.
    mild: bool,
}

impl Gen<'_> {
    fn leaf(&mut self, ty: Ty) -> E {
        let found: Vec<usize> = (0..self.vars.len())
            .filter(|&i| self.vars[i].ty() == ty)
            .collect();
        if !found.is_empty() && self.rng.chance(45) {
            E::Var(ty, self.rng.pick(&found))
        } else if self.mild && self.rng.chance(90) {
            E::Lit(V::mild(ty, self.rng))
        } else {
            E::Lit(V::random(ty, self.rng))
        }
    }

    fn any_type(&mut self) -> Ty {
        self.rng.pick(&TYPES)
    }

    fn expr(&mut self, ty: Ty, depth: usize) -> E {
        if depth == 0 || self.rng.chance(30) {
            return self.leaf(ty);
        }
        let d = depth - 1;
        if !self.constant && self.rng.chance(22) {
            return match self.rng.below(4) {
                0 => {
                    let n = 1 + self.rng.below(3);
                    let items = (0..n).map(|_| self.expr(ty, d)).collect();
                    let at = if self.state || self.rng.chance(85) {
                        E::Lit(V::Int(self.rng.below(n) as i64))
                    } else {
                        self.expr(Ty::Int, d)
                    };
                    E::Index(items, Box::new(at))
                }
                1 => {
                    let key = self.rng.pick(&KEY_TYPES);
                    // Two equal keys are an error.
                    let n = if self.state { 1 } else { 1 + self.rng.below(2) };
                    let pairs = (0..n)
                        .map(|_| (self.expr(key, d), self.expr(ty, d)))
                        .collect();
                    E::MapGet(
                        pairs,
                        Box::new(self.expr(key, d)),
                        Box::new(self.expr(ty, d)),
                    )
                }
                2 => {
                    let other = self.any_type();
                    let second = self.rng.chance(50);
                    let (a, b) = if second { (other, ty) } else { (ty, other) };
                    E::Field(Box::new(self.expr(a, d)), Box::new(self.expr(b, d)), second)
                }
                _ => E::Same(Box::new(self.expr(ty, d))),
            };
        }
        match ty {
            Ty::Int | Ty::Byte | Ty::F64 | Ty::F32 => match self.rng.below(10) {
                0 | 1 => {
                    let from = if self.rng.chance(20) && ty != Ty::F64 && ty != Ty::F32 {
                        Ty::Color
                    } else {
                        self.rng.pick(&NUMBERS)
                    };
                    let operand = self.expr(from, d);
                    let conversion = E::Conv(ty, Box::new(operand.clone()));
                    if conversion.has_oversized_literal() {
                        // Adding zero makes it a conversion at runtime.
                        let zero = E::Lit(V::F64(0.0));
                        E::Conv(ty, Box::new(E::Bin("+", Box::new(operand), Box::new(zero))))
                    } else {
                        conversion
                    }
                }
                2 if ty != Ty::Byte => E::Neg(Box::new(self.expr(ty, d))),
                3 if ty == Ty::Int && !self.constant => {
                    let item = self.any_type();
                    let n = 1 + self.rng.below(3);
                    E::Len((0..n).map(|_| self.expr(item, d)).collect())
                }
                4 if ty == Ty::Int && self.state => match self.rng.below(4) {
                    0 => E::XsLen,
                    1 => E::XsGet(Box::new(E::Lit(V::Int(self.rng.below(3) as i64)))),
                    2 => E::MapOr(
                        Box::new(self.expr(Ty::Int, d)),
                        Box::new(self.expr(Ty::Int, d)),
                    ),
                    _ if self.counters > 0 => E::Counter(self.rng.below(self.counters)),
                    _ => E::XsLen,
                },
                _ => {
                    let op = self.rng.pick(&["+", "-", "*", "/", "%"]);
                    E::Bin(op, Box::new(self.expr(ty, d)), Box::new(self.expr(ty, d)))
                }
            },
            Ty::Bool => match self.rng.below(5) {
                0 => E::Not(Box::new(self.expr(Ty::Bool, d))),
                1 => {
                    let op = self.rng.pick(&["&&", "||"]);
                    E::Bin(
                        op,
                        Box::new(self.expr(Ty::Bool, d)),
                        Box::new(self.expr(Ty::Bool, d)),
                    )
                }
                2 => {
                    let op = self.rng.pick(&["==", "!="]);
                    let of = self.any_type();
                    E::Bin(op, Box::new(self.expr(of, d)), Box::new(self.expr(of, d)))
                }
                _ => {
                    let op = self.rng.pick(&["<", "<=", ">", ">="]);
                    let of = self.rng.pick(&NUMBERS);
                    E::Bin(op, Box::new(self.expr(of, d)), Box::new(self.expr(of, d)))
                }
            },
            Ty::Color => {
                let from = self.rng.pick(&[Ty::Int, Ty::Byte]);
                let number = if self.rng.chance(60) {
                    // The value of a member, so that the conversion succeeds.
                    let member = self.rng.pick(&[1, 2, 7]);
                    E::Lit(if from == Ty::Int {
                        V::Int(i64::from(member))
                    } else {
                        V::Byte(member)
                    })
                } else {
                    self.expr(from, d)
                };
                E::Conv(Ty::Color, Box::new(number))
            }
            Ty::Str => self.leaf(ty),
        }
    }
}

const PRELUDE: &str = "struct Pair[A any, B any] {\nA first;\nB second;\n}\n\nenum Color {\nRed = 1,\nGreen = 2,\nBlue = 7,\n}\n\nfn Same[T any](T value) T {\nreturn value;\n}\n\nfn Main() {\n}\n\n";

/// Formats and compiles a program. The error is the compiler's message.
fn compile(source: &str) -> Result<Vec<u8>, String> {
    compile_as(source, Language::PlusPlus)
}

fn compile_as(source: &str, language: Language) -> Result<Vec<u8>, String> {
    let formatted = formatter::format(source)?;
    let module = compiler::compile_named_for_language(
        &[&formatted],
        false,
        None,
        &[],
        &Registry::default(),
        language,
    )?;
    binary::encode(&module)
}

/// The components the generated user interface uses; its host registers them.
fn components_registry() -> Result<Registry, String> {
    use nexa::contracts::Component;
    let mut registry = Registry::default();
    for component in [
        Component::named("column").slot("content"),
        Component::named("text").property("text", Type::String),
        Component::named("button")
            .property("text", Type::String)
            .event("click", &[]),
        Component::named("input")
            .property("value", Type::String)
            .event("change", &[Type::String]),
    ] {
        registry.register_component(component)?;
    }
    Ok(registry)
}

/// Compiles a program that must be valid and checks what holds for every such program.
fn valid(source: &str) -> Result<Vec<u8>, String> {
    valid_as(source, Language::PlusPlus)
}

fn valid_as(source: &str, language: Language) -> Result<Vec<u8>, String> {
    let formatted = formatter::format(source)?;
    if formatter::format(&formatted)? != formatted {
        return Err("formatting a formatted program changes it".into());
    }
    let bytes =
        compile_as(&formatted, language).map_err(|e| format!("valid program rejected: {e}"))?;
    let module = binary::decode(&bytes)?;
    verifier::verify(&module).map_err(|e| format!("verifier rejects compiler output: {e}"))?;
    if binary::encode(&module)? != bytes {
        return Err("decoding and encoding changes the bytes".into());
    }
    if compile_as(&formatted, language)? != bytes {
        return Err("compiling twice gives different bytes".into());
    }
    Ok(bytes)
}

fn machine(bytes: &[u8]) -> Result<Vm, String> {
    Vm::new(linker::Program::link(bytes, &[])?, Limits::default())
}

/// A VM whose host offers `host::Get`.
fn host_machine(bytes: &[u8]) -> Result<Vm, String> {
    let mut registry = Registry::default();
    registry.declare_function("host::Get", &[Type::Int], Some(Type::Int))?;
    Vm::new(
        linker::Program::link_with_registry(bytes, &[], &registry)?,
        Limits::default(),
    )
}

fn matches(value: &Value, expected: &V) -> bool {
    match (value, expected) {
        (Value::Int(a), V::Int(b)) => a == b,
        (Value::Byte(a), V::Byte(b)) => a == b,
        (Value::Bool(a), V::Bool(b)) => a == b,
        (Value::Float64(a), V::F64(b)) => f64::from_bits(*a) == *b,
        (Value::Float(FloatWidth::F32, a), V::F32(b)) => {
            a.len() == 4 && f32::from_le_bytes([a[0], a[1], a[2], a[3]]) == *b
        }
        (Value::String(a), V::Str(b)) => &**a == *b,
        _ => false,
    }
}

/// Runs `Run()` and compares it with the reference result.
fn expect(bytes: &[u8], expected: &Result<V, ()>, what: &str) -> Result<(), String> {
    let actual = machine(bytes)?.invoke("Run", &[]);
    match (&actual, expected) {
        (Ok(Some(value)), Ok(v)) if matches(value, v) => Ok(()),
        (Err(_), Err(())) => Ok(()),
        _ => Err(format!(
            "{what}: VM gives {actual:?}, reference {expected:?}"
        )),
    }
}

/// Rewrites operators into one temporary variable each, keeping `&&` and `||` whole.
fn lower(e: &E, lines: &mut String, next: &mut usize) -> String {
    let text = match e {
        E::Neg(a) | E::Not(a) => {
            let sign = if matches!(e, E::Neg(_)) { "-" } else { "!" };
            let operand = lower(a, lines, next);
            let gap = if operand.starts_with('-') { " " } else { "" };
            format!("{sign}{gap}{operand}")
        }
        E::Conv(t, a) => format!("{}({})", t.name(), lower(a, lines, next)),
        E::Bin(op, a, b) if precedence(op) > 2 => {
            let a = lower(a, lines, next);
            format!("{a} {op} {}", lower(b, lines, next))
        }
        E::Lit(_) | E::Var(..) => return e.emit(7),
        other => other.emit(0),
    };
    let name = format!("t{next}");
    *next += 1;
    lines.push_str(&format!("{} {name} = {text};\n", e.ty().name()));
    name
}

/// Checks one expression as runtime code, as a constant and rewritten.
/// Returns whether the reference stops with a runtime error.
fn check_expression(vars: &[V], expr: &E, rng: &mut Rng) -> Result<bool, String> {
    let expr = if expr.ty() == Ty::Color {
        E::Conv(Ty::Int, Box::new(expr.clone()))
    } else {
        expr.clone()
    };
    let env = Env {
        vars: vars.to_vec(),
        ..Env::default()
    };
    let expected = expr.eval(&env);
    let ty = expr.ty().name();
    let text = expr.emit(0);
    let mut locals = String::new();
    for (i, v) in vars.iter().enumerate() {
        locals.push_str(&format!(
            "{} v{i} = {};\n",
            v.ty().name(),
            v.initializer(rng)
        ));
    }
    let run = |body: &str| format!("{PRELUDE}export fn Run() {ty} {{\n{locals}{body}}}\n");

    let source = run(&format!("return {text};\n"));
    let bytes = valid(&source).map_err(|e| format!("{e}\n{source}"))?;
    expect(&bytes, &expected, "runtime").map_err(|e| format!("{e}\n{source}"))?;

    if expr.is_constant() {
        let mut constants = String::new();
        for (i, v) in vars.iter().enumerate() {
            constants.push_str(&format!(
                "const {} v{i} = {};\n",
                v.ty().name(),
                v.initializer(rng)
            ));
        }
        let source = format!(
            "{PRELUDE}{constants}const {ty} Result = {text};\n\nexport fn Run() {ty} {{\nreturn Result;\n}}\n"
        );
        match (compile(&source), &expected) {
            (Ok(bytes), _) => {
                expect(&bytes, &expected, "constant").map_err(|e| format!("{e}\n{source}"))?
            }
            (Err(_), Err(())) => {}
            (Err(e), Ok(_)) => return Err(format!("constant rejected: {e}\n{source}")),
        }
        // A skipped operand is only type-checked, whatever computing it would do.
        let same = |op| E::Bin(op, Box::new(expr.clone()), Box::new(expr.clone())).emit(3);
        let source = format!(
            "{PRELUDE}{constants}const bool A = true || {};\nconst bool B = false && {};\n\nexport fn Run() bool {{\nreturn A && !B;\n}}\n",
            same("=="),
            same("!=")
        );
        let bytes =
            compile(&source).map_err(|e| format!("skipped operand rejected: {e}\n{source}"))?;
        expect(&bytes, &Ok(V::Bool(true)), "skipped").map_err(|e| format!("{e}\n{source}"))?;
    }

    if expected.is_ok() {
        let mut lines = String::new();
        let mut next = 0;
        let result = lower(&expr, &mut lines, &mut next);
        let source = run(&format!("{lines}return {result};\n"));
        let bytes = valid(&source).map_err(|e| format!("{e}\n{source}"))?;
        expect(&bytes, &expected, "temporaries").map_err(|e| format!("{e}\n{source}"))?;
    }
    Ok(expected.is_err())
}

/// Puts an operand of the wrong type under one operator; `None` without an operator.
fn break_types(expr: &E, rng: &mut Rng) -> Option<E> {
    fn operators(e: &E) -> usize {
        let own = usize::from(matches!(
            e,
            E::Neg(_) | E::Not(_) | E::Bin(..) | E::Conv(..)
        ));
        own + e.kids().iter().map(|k| operators(k)).sum::<usize>()
    }
    fn apply(e: &mut E, skip: &mut usize, side: usize) {
        if matches!(e, E::Neg(_) | E::Not(_) | E::Bin(..) | E::Conv(..)) {
            if *skip == 0 {
                let mut kids = e.kids_mut();
                let index = side % kids.len();
                let wrong = if kids[index].ty() == Ty::Str {
                    V::Bool(true)
                } else {
                    V::Str("a")
                };
                *kids[index] = E::Lit(wrong);
                *skip = usize::MAX;
                return;
            }
            *skip -= 1;
        }
        for kid in e.kids_mut() {
            if *skip != usize::MAX {
                apply(kid, skip, side);
            }
        }
    }
    let count = operators(expr);
    if count == 0 {
        return None;
    }
    let mut broken = expr.clone();
    let mut skip = rng.below(count);
    apply(&mut broken, &mut skip, rng.below(2));
    Some(broken)
}

fn check_rejected(vars: &[V], broken: &E, rng: &mut Rng) -> Result<(), String> {
    let mut locals = String::new();
    let mut constants = String::new();
    for (i, v) in vars.iter().enumerate() {
        let value = v.initializer(rng);
        locals.push_str(&format!("{} v{i} = {value};\n", v.ty().name()));
        constants.push_str(&format!("const {} v{i} = {value};\n", v.ty().name()));
    }
    let ty = broken.ty().name();
    let source = format!(
        "{PRELUDE}export fn Run() {ty} {{\n{locals}return {};\n}}\n",
        broken.emit(0)
    );
    if compile(&source).is_ok() {
        return Err(format!("ill-typed program accepted\n{source}"));
    }
    if broken.is_constant() {
        let same = E::Bin("==", Box::new(broken.clone()), Box::new(broken.clone())).emit(3);
        let source = format!("{PRELUDE}{constants}const bool A = true || {same};\n");
        if compile(&source).is_ok() {
            return Err(format!("ill-typed skipped operand accepted\n{source}"));
        }
    }
    Ok(())
}

/// Checks array and map constants, evaluated and skipped.
fn check_aggregate(rng: &mut Rng) -> Result<(), String> {
    let item = rng.pick(&TYPES);
    let key = rng.pick(&KEY_TYPES);
    let n = 1 + rng.below(3);
    let mut gen = Gen {
        rng,
        vars: &[],
        state: false,
        counters: 0,
        constant: true,
        mild: false,
    };
    let items: Vec<E> = (0..n).map(|_| gen.expr(item, 3)).collect();
    let keys: Vec<E> = (0..n).map(|_| gen.expr(key, 2)).collect();
    let env = Env::default();
    let values: Result<Vec<V>, ()> = items.iter().map(|e| e.eval(&env)).collect();
    let key_values: Result<Vec<V>, ()> = keys.iter().map(|e| e.eval(&env)).collect();
    let distinct = key_values
        .as_ref()
        .is_ok_and(|k| (0..k.len()).all(|i| !k[..i].contains(&k[i])));
    let (name, key_name) = (item.name(), key.name());
    let list = items
        .iter()
        .map(|e| e.emit(0))
        .collect::<Vec<_>>()
        .join(", ");
    let pairs = keys
        .iter()
        .zip(&items)
        .map(|(k, v)| format!("{}: {}", k.emit(0), v.emit(0)))
        .collect::<Vec<_>>()
        .join(", ");
    for (declaration, ok) in [
        (
            format!("const {name}[] A = {name}[]{{{list}}};\n"),
            values.is_ok(),
        ),
        (
            format!("const map[{key_name}, {name}] A = map[{key_name}, {name}]{{{pairs}}};\n"),
            values.is_ok() && distinct,
        ),
    ] {
        let source =
            format!("{PRELUDE}{declaration}\nexport fn Run() int {{\nreturn len(A);\n}}\n");
        match compile(&source) {
            Ok(bytes) if ok => expect(&bytes, &Ok(V::Int(n as i64)), "aggregate")
                .map_err(|e| format!("{e}\n{source}"))?,
            Ok(_) => return Err(format!("invalid aggregate constant accepted\n{source}")),
            Err(e) if ok => return Err(format!("aggregate constant rejected: {e}\n{source}")),
            Err(_) => {}
        }
    }
    for skipped in [
        format!("{name}[]{{{list}}} == {name}[]{{}}"),
        format!("map[{key_name}, {name}]{{{pairs}}} == map[{key_name}, {name}]{{}}"),
    ] {
        let source = format!("{PRELUDE}const bool A = true || {skipped};\n");
        compile(&source).map_err(|e| format!("skipped aggregate rejected: {e}\n{source}"))?;
    }
    Ok(())
}

#[derive(Clone, Debug)]
enum S {
    Set(usize, E),
    Bump(usize, bool),
    If(E, Vec<S>, Vec<S>),
    Loop(u8, Vec<S>),
    Switch(E, Vec<(Vec<i64>, Vec<S>)>, Vec<S>),
    LeaveIf(E, bool),
    Push(E),
    Put(E, E),
    Copy(E),
    MapPut(E, E),
    MapDrop(E),
    RangeXs,
    RangeMap,
    Add(E),
    /// `emit E{n}(value);`, only in tests/grammar_fuzz/tasks.rs.
    Emit(u8, E),
    /// An event of a struct value with that many handlers; a copy of the value,
    /// which has none, raises it too. Only in tests/grammar_fuzz/tasks.rs.
    Raise(E, u8, E),
}

/// What a turn has emitted; it is delivered when the turn has committed.
#[derive(Clone, Copy, Debug)]
enum Raised {
    Module(u8, i64),
    Struct(u8, i64),
}

const VARIABLES: [Ty; 7] = [
    Ty::Int,
    Ty::Int,
    Ty::Byte,
    Ty::Bool,
    Ty::F64,
    Ty::Str,
    Ty::F32,
];

/// Generates a block; `loops` is the number of enclosing loops.
fn block(rng: &mut Rng, vars: &[V], depth: usize, loops: usize) -> Vec<S> {
    let count = 1 + rng.below(3 + depth);
    (0..count)
        .map(|_| statement(rng, vars, depth, loops))
        .collect()
}

fn statement(rng: &mut Rng, vars: &[V], depth: usize, loops: usize) -> S {
    let value = |rng: &mut Rng, ty: Ty| {
        Gen {
            rng,
            vars,
            state: true,
            counters: loops,
            constant: false,
            mild: true,
        }
        .expr(ty, 2)
    };
    let choice = rng.below(if depth == 0 { 9 } else { 14 });
    match choice {
        0 | 1 => {
            let i = rng.below(VARIABLES.len());
            S::Set(i, value(rng, VARIABLES[i]))
        }
        2 => S::Bump(rng.below(3), rng.chance(50)),
        3 => S::Push(value(rng, Ty::Int)),
        4 => {
            let at = E::Lit(V::Int(rng.below(3) as i64));
            S::Put(at, value(rng, Ty::Int))
        }
        5 => S::MapPut(value(rng, Ty::Int), value(rng, Ty::Int)),
        6 => S::MapDrop(value(rng, Ty::Int)),
        7 => S::Add(value(rng, Ty::Int)),
        8 if loops > 0 => S::LeaveIf(value(rng, Ty::Bool), rng.chance(50)),
        8 => S::Copy(value(rng, Ty::Int)),
        9 => S::If(
            value(rng, Ty::Bool),
            block(rng, vars, depth - 1, loops),
            block(rng, vars, depth - 1, loops),
        ),
        10 => S::Loop(rng.below(4) as u8, block(rng, vars, depth - 1, loops + 1)),
        11 => {
            let subject = value(rng, Ty::Int);
            let mut label = -1;
            let cases = (0..1 + rng.below(3))
                .map(|_| {
                    let labels = (0..1 + rng.below(2))
                        .map(|_| {
                            label += 1 + rng.below(2) as i64;
                            label
                        })
                        .collect();
                    (labels, block(rng, vars, depth - 1, loops))
                })
                .collect();
            S::Switch(subject, cases, block(rng, vars, depth - 1, loops))
        }
        12 => S::RangeXs,
        _ => S::RangeMap,
    }
}

enum Flow {
    Next,
    Break,
    Continue,
}

fn execute(statements: &[S], env: &mut Env) -> Result<Flow, ()> {
    let mix = |total: i64, value: i64| total % 1000 + value % 1000;
    for statement in statements {
        let flow = match statement {
            S::Set(i, e) => {
                env.vars[*i] = e.eval(env)?;
                Flow::Next
            }
            S::Bump(i, up) => {
                let one = if VARIABLES[*i] == Ty::Byte {
                    V::Byte(1)
                } else {
                    V::Int(1)
                };
                let op = if *up { "+" } else { "-" };
                env.vars[*i] = arithmetic(op, env.vars[*i].clone(), one)?;
                Flow::Next
            }
            S::If(condition, then, other) => {
                if condition.eval(env)? == V::Bool(true) {
                    execute(then, env)?
                } else {
                    execute(other, env)?
                }
            }
            S::Loop(n, body) => {
                env.counters.push(0);
                let level = env.counters.len() - 1;
                while env.counters[level] < i64::from(*n) {
                    if matches!(execute(body, env)?, Flow::Break) {
                        break;
                    }
                    env.counters[level] += 1;
                }
                env.counters.pop();
                Flow::Next
            }
            S::Switch(subject, cases, other) => {
                let V::Int(value) = subject.eval(env)? else {
                    unreachable!("switch on int");
                };
                let body = cases
                    .iter()
                    .find(|(labels, _)| labels.contains(&value))
                    .map_or(other, |(_, body)| body);
                match execute(body, env)? {
                    Flow::Break => Flow::Next,
                    flow => flow,
                }
            }
            S::LeaveIf(condition, stop) => match (condition.eval(env)?, stop) {
                (V::Bool(true), true) => Flow::Break,
                (V::Bool(true), false) => Flow::Continue,
                _ => Flow::Next,
            },
            S::Push(e) => {
                let value = int(e.eval(env)?);
                env.xs.push(value);
                Flow::Next
            }
            S::Put(at, e) => {
                let at = usize::try_from(int(at.eval(env)?)).map_err(|_| ())?;
                let value = int(e.eval(env)?);
                *env.xs.get_mut(at).ok_or(())? = value;
                Flow::Next
            }
            S::Copy(e) => {
                // Changing the copy must leave `xs` alone.
                int(e.eval(env)?);
                env.total = mix(env.total, env.xs.len() as i64 + 1);
                Flow::Next
            }
            S::MapPut(k, v) => {
                let key = int(k.eval(env)?);
                let value = int(v.eval(env)?);
                env.m.insert(key, value);
                Flow::Next
            }
            S::MapDrop(k) => {
                let key = int(k.eval(env)?);
                env.m.remove(&key);
                Flow::Next
            }
            S::RangeXs => {
                for x in env.xs.clone() {
                    env.total = mix(env.total, x);
                }
                Flow::Next
            }
            S::RangeMap => {
                for (k, x) in env.m.clone() {
                    env.total = env.total % 1000 + k % 1000 * 3 + x % 1000;
                }
                Flow::Next
            }
            S::Add(e) => {
                let value = int(e.eval(env)?);
                env.total = mix(env.total, value);
                Flow::Next
            }
            S::Emit(event, e) => {
                let value = int(e.eval(env)?);
                env.emitted.push(Raised::Module(*event, value));
                Flow::Next
            }
            S::Raise(e, handlers, copied) => {
                let value = int(e.eval(env)?);
                env.emitted
                    .extend((0..*handlers).map(|handler| Raised::Struct(handler, value)));
                int(copied.eval(env)?);
                env.total = mix(env.total, value);
                Flow::Next
            }
        };
        if !matches!(flow, Flow::Next) {
            return Ok(flow);
        }
    }
    Ok(Flow::Next)
}

fn write(statements: &[S], out: &mut String, loops: usize, next: &mut usize) {
    for statement in statements {
        *next += 1;
        let n = *next;
        match statement {
            S::Set(i, e) => out.push_str(&format!("v{i} = {};\n", e.emit(0))),
            S::Bump(i, up) => out.push_str(&format!("v{i}{};\n", if *up { "++" } else { "--" })),
            S::If(condition, then, other) => {
                out.push_str(&format!("if {} {{\n", condition.emit(0)));
                write(then, out, loops, next);
                out.push_str("} else {\n");
                write(other, out, loops, next);
                out.push_str("}\n");
            }
            S::Loop(count, body) => {
                out.push_str(&format!("for int i{loops} = 0; i{loops} < {count}; i{loops}++ {{\n"));
                write(body, out, loops + 1, next);
                out.push_str("}\n");
            }
            S::Switch(subject, cases, other) => {
                out.push_str(&format!("switch {} {{\n", subject.emit(0)));
                for (labels, body) in cases {
                    let labels = labels.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
                    out.push_str(&format!("case {labels}:\n"));
                    write(body, out, loops, next);
                }
                out.push_str("default:\n");
                write(other, out, loops, next);
                out.push_str("}\n");
            }
            S::LeaveIf(condition, stop) => out.push_str(&format!(
                "if {} {{\n{};\n}}\n",
                condition.emit(0),
                if *stop { "break" } else { "continue" }
            )),
            S::Push(e) => out.push_str(&format!("xs = append(xs, {});\n", e.emit(0))),
            S::Put(at, e) => out.push_str(&format!("xs[{}] = {};\n", at.emit(0), e.emit(0))),
            S::Copy(e) => out.push_str(&format!(
                "int[] c{n} = xs;\nc{n} = append(c{n}, {});\nc{n}[0] = 9;\ntotal = total % 1000 + len(c{n}) % 1000;\n",
                e.emit(0)
            )),
            S::MapPut(k, v) => out.push_str(&format!("m[{}] = {};\n", k.emit(0), v.emit(0))),
            S::MapDrop(k) => out.push_str(&format!("m = remove(m, {});\n", k.emit(0))),
            S::RangeXs => out.push_str(&format!(
                "for int r{n}, int x{n} = range xs {{\ntotal = total % 1000 + x{n} % 1000;\n}}\n"
            )),
            S::RangeMap => out.push_str(&format!(
                "for int k{n}, int x{n} = range m {{\ntotal = total % 1000 + k{n} % 1000 * 3 + x{n} % 1000;\n}}\n"
            )),
            S::Add(e) => out.push_str(&format!("total = total % 1000 + {} % 1000;\n", e.emit(7))),
            S::Emit(event, e) => out.push_str(&format!("emit E{event}({});\n", e.emit(0))),
            S::Raise(e, handlers, copied) => {
                out.push_str(&format!("Probe p{n};\n"));
                for (handler, factor) in ["", " * 2"].iter().take(usize::from(*handlers)).enumerate() {
                    out.push_str(&format!(
                        "onevent p{n}.Changed(int y{n}x{handler}) {{\ntotal = total % 1000{factor} + y{n}x{handler} % 1000;\n}}\n"
                    ));
                }
                out.push_str(&format!(
                    "p{n}.Set({});\nProbe q{n} = p{n};\nq{n}.Set({});\ntotal = total % 1000 + p{n}.value % 1000;\n",
                    e.emit(0),
                    copied.emit(0)
                ));
            }
        }
    }
}

fn result_types() -> String {
    let scalars = VARIABLES.map(Ty::name).join(", ");
    format!("({scalars}, int[], map[int, int], int)")
}

fn returned() -> String {
    let scalars: Vec<String> = (0..VARIABLES.len()).map(|i| format!("v{i}")).collect();
    format!("return {}, xs, m, total;\n", scalars.join(", "))
}

fn literals(env: &Env) -> (String, String) {
    let xs = env
        .xs
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let m = env
        .m
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    (format!("int[]{{{xs}}}"), format!("map[int, int]{{{m}}}"))
}

fn same_state(actual: &Value, env: &Env) -> bool {
    let Value::Tuple(_, parts) = actual else {
        return false;
    };
    let n = VARIABLES.len();
    let ints = |v: &Value, want: &i64| matches!(v, Value::Int(a) if a == want);
    parts.len() == n + 3
        && parts.iter().zip(&env.vars).all(|(a, b)| matches(a, b))
        && matches!(&parts[n], Value::Sequence(_, xs)
            if xs.len() == env.xs.len() && xs.iter().zip(&env.xs).all(|(a, b)| ints(a, b)))
        && matches!(&parts[n + 1], Value::Map(_, m)
            if m.len() == env.m.len()
                && m.iter().zip(&env.m).all(|((k, v), (ek, ev))| ints(k, ek) && ints(v, ev)))
        && ints(&parts[n + 2], &env.total)
}

/// Writes a program for tools/fuzz_wasm.mjs when NEXA_FUZZ_WASM names a directory.
/// The script calls `Check()`, which must return true, or `Run()`, which must fail.
fn export(name: &str, bytes: &[u8], stops: bool) -> Result<(), String> {
    let Ok(directory) = std::env::var("NEXA_FUZZ_WASM") else {
        return Ok(());
    };
    let (function, expected) = if stops {
        ("Run", "error")
    } else {
        ("Check", "true")
    };
    let path = std::path::Path::new(&directory);
    let write = |extension: &str, data: &[u8]| {
        std::fs::write(path.join(format!("{name}.{extension}")), data).map_err(|e| e.to_string())
    };
    write("nxb", bytes)?;
    let call = format!("{} {expected}\n", Id::symbol("function", function).get());
    write("expect", call.as_bytes())
}

/// Writes an expression as a program that checks its own result.
fn export_expression(seed: u64, vars: &[V], expr: &E) -> Result<(), String> {
    if std::env::var_os("NEXA_FUZZ_WASM").is_none() {
        return Ok(());
    }
    let expr = if expr.ty() == Ty::Color {
        E::Conv(Ty::Int, Box::new(expr.clone()))
    } else {
        expr.clone()
    };
    let expected = expr.eval(&Env {
        vars: vars.to_vec(),
        ..Env::default()
    });
    let mut source = format!("{PRELUDE}export fn Run() {} {{\n", expr.ty().name());
    for (i, v) in vars.iter().enumerate() {
        source.push_str(&format!("{} v{i} = {};\n", v.ty().name(), v.literal()));
    }
    source.push_str(&format!("return {};\n}}\n", expr.emit(0)));
    if let Ok(value) = &expected {
        source.push_str(&format!(
            "\nexport fn Check() bool {{\nreturn Run() == {};\n}}\n",
            value.literal()
        ));
    }
    let bytes = valid(&source).map_err(|e| format!("{e}\n{source}"))?;
    if expected.is_ok() {
        let checked = machine(&bytes)?.invoke("Check", &[]);
        if checked != Ok(Some(Value::Bool(true))) {
            return Err(format!("Check() gives {checked:?}\n{source}"));
        }
    }
    export(&format!("expression-{seed}"), &bytes, expected.is_err())
}

/// The statements of `Run`; a violation goes in front of the statement it names.
fn program_text(vars: &[V], body: &[S], violation: Option<(usize, &str)>) -> String {
    let mut text = String::new();
    for (i, v) in vars.iter().enumerate() {
        text.push_str(&format!("{} v{i} = {};\n", v.ty().name(), v.literal()));
    }
    text.push_str(
        "int[] xs = int[]{1, 2, 3};\nmap[int, int] m = map[int, int]{};\nint total = 0;\n",
    );
    let at = violation.map_or(body.len(), |(at, _)| at);
    let mut next = 0;
    write(&body[..at], &mut text, 0, &mut next);
    if let Some((_, line)) = violation {
        text.push_str(line);
        text.push('\n');
    }
    write(&body[at..], &mut text, 0, &mut next);
    text.push_str(&returned());
    text
}

/// Statements that each break one rule of the language.
const VIOLATIONS: [&str; 44] = [
    "undeclared = 1;",
    "int v0 = 1;",
    "if true {\nint v0 = 2;\n}",
    "for int v1 = 0; v1 < 1; v1++ {\n}",
    "for int total, int x = range xs {\n}",
    "v0 = \"a\";",
    "v5 = 1;",
    "v3 = v3 + true;",
    "v5 = v5 + v5;",
    "v5++;",
    "v3--;",
    "v0 = v0 + v2;",
    "v4 = v4 + v6;",
    "v0 = v4;",
    "v4 = v0;",
    "v2 = v0;",
    "break;",
    "continue;",
    "return;",
    "return v0;",
    "int q = len(v0);",
    "int q = v0[0];",
    "int q = xs[true];",
    "int q = m[0];",
    "m[true] = 1;",
    "xs = append(xs, \"a\");",
    "int q = Same[int](\"a\");",
    "int q = Same(v0);",
    "int q = Same[int](v0, v1);",
    "const int K = 1;\nK = 2;",
    "byte q = 256;",
    "byte q = -1;",
    "int q = 9223372036854775808;",
    "float32 q = float32(1e300);",
    "Color q = 1;",
    "Color q = Color::Yellow;",
    "Pair[int, int] q = Pair[int, int]{first: 1};",
    "Pair[int, int] q = Pair[int, int]{first: 1, second: 2, third: 3};",
    "int q = await v0;",
    "int q = missing();",
    "if v0 {\n}",
    "switch v0 {\ncase \"a\":\nv0 = 1;\n}",
    "int q, int r = v0;",
    "defer missing();",
];

/// The program with one violation in it must not compile.
fn check_violation(vars: &[V], body: &[S], rng: &mut Rng) -> Result<(), String> {
    // A second return leaves the rest of the function unreachable.
    let early = returned();
    let line = if rng.chance(3) {
        early.as_str()
    } else {
        rng.pick(&VIOLATIONS)
    };
    let at = rng.below(body.len() + 1);
    let text = program_text(vars, body, Some((at, line)));
    let source = format!("{PRELUDE}export fn Run() {} {{\n{text}}}\n", result_types());
    if compile(&source).is_ok() {
        return Err(format!("rule violation accepted: {line}\n{source}"));
    }
    Ok(())
}

/// Runs one function body and checks the whole final state.
fn check_program(vars: &[V], body: &[S], seed: Option<u64>) -> Result<bool, String> {
    let mut env = Env {
        vars: vars.to_vec(),
        xs: vec![1, 2, 3],
        ..Env::default()
    };
    let outcome = execute(body, &mut env).map(|_| ());
    let text = program_text(vars, body, None);
    let mut source = format!("{PRELUDE}export fn Run() {} {{\n{text}}}\n", result_types());
    if outcome.is_ok() {
        // The program checks its own result, for the VMs that are not driven from here.
        let (xs, m) = literals(&env);
        let names: Vec<String> = VARIABLES
            .iter()
            .enumerate()
            .map(|(i, t)| format!("{} a{i}", t.name()))
            .collect();
        let tests: Vec<String> = env
            .vars
            .iter()
            .enumerate()
            .map(|(i, v)| format!("a{i} == {}", v.literal()))
            .collect();
        source.push_str(&format!(
            "\nexport fn Check() bool {{\n{}, int[] ax, map[int, int] am, int at = Run();\nreturn {} && ax == {xs} && am == {m} && at == {};\n}}\n",
            names.join(", "),
            tests.join(" && "),
            env.total
        ));
    }
    let fail = |message: String| format!("{message}\n{source}");
    let bytes = valid(&source).map_err(fail)?;
    let actual = machine(&bytes)?.invoke("Run", &[]);
    match (&actual, outcome) {
        (Ok(Some(value)), Ok(())) if same_state(value, &env) => {
            let checked = machine(&bytes)?.invoke("Check", &[]);
            if checked != Ok(Some(Value::Bool(true))) {
                return Err(fail(format!("Check() gives {checked:?}")));
            }
        }
        (Err(_), Err(())) => {}
        _ => {
            return Err(fail(format!(
                "VM gives {actual:?}, reference {outcome:?} with {:?} {:?} {:?} {}",
                env.vars, env.xs, env.m, env.total
            )))
        }
    }
    if let Some(seed) = seed {
        export(&format!("program-{seed}"), &bytes, outcome.is_err())?;
    }
    Ok(outcome.is_err())
}

/// Calls functions on persistent state in a random order, with snapshot and restore.
fn check_machine(vars: &[V], steps: &[Vec<S>], calls: &[(usize, bool)]) -> Result<bool, String> {
    let mut source = PRELUDE.to_string();
    for (i, v) in vars.iter().enumerate() {
        source.push_str(&format!(
            "persist {} v{i} = {};\n",
            v.ty().name(),
            v.literal()
        ));
    }
    source.push_str("persist int[] xs = int[]{1, 2, 3};\npersist map[int, int] m = map[int, int]{};\npersist int total = 0;\n\n");
    for (i, body) in steps.iter().enumerate() {
        source.push_str(&format!("export fn Step{i}() {{\n"));
        write(body, &mut source, 0, &mut 0);
        source.push_str("}\n\n");
    }
    source.push_str(&format!(
        "export fn Read() {} {{\n{}}}\n",
        result_types(),
        returned()
    ));
    let fail = |message: String| format!("{message}\n{source}");
    let bytes = valid(&source).map_err(fail)?;
    let mut vm = machine(&bytes)?;
    let mut env = Env {
        vars: vars.to_vec(),
        xs: vec![1, 2, 3],
        ..Env::default()
    };
    let mut stopped = false;
    for (number, &(step, reload)) in calls.iter().enumerate() {
        if reload {
            let snapshot = vm.persistent_snapshot().map_err(fail)?;
            vm = machine(&bytes)?;
            vm.restore_persistent(&snapshot).map_err(fail)?;
        }
        // A failing call changes nothing.
        let mut attempt = env.clone();
        let outcome = execute(&steps[step], &mut attempt).map(|_| ());
        let actual = vm.invoke(&format!("Step{step}"), &[]);
        stopped |= outcome.is_err();
        if actual.is_ok() != outcome.is_ok() {
            return Err(fail(format!(
                "call {number} Step{step}: VM {actual:?}, reference {outcome:?}"
            )));
        }
        if outcome.is_ok() {
            env = attempt;
        }
        let state = vm.invoke("Read", &[]).map_err(fail)?;
        if !state.as_ref().is_some_and(|s| same_state(s, &env)) {
            return Err(fail(format!(
                "state after call {number} Step{step}: VM {state:?}, reference {:?} {:?} {:?} {}",
                env.vars, env.xs, env.m, env.total
            )));
        }
    }
    Ok(stopped)
}

/// Replaces nodes by simpler ones for as long as the failure stays.
fn shrink(expr: &E, fails: &dyn Fn(&E) -> bool) -> E {
    fn at<'a>(e: &'a mut E, path: &[usize]) -> &'a mut E {
        match path.split_first() {
            None => e,
            Some((&i, rest)) => at(e.kids_mut().swap_remove(i), rest),
        }
    }
    fn paths(e: &E, here: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        out.push(here.clone());
        for (i, kid) in e.kids().iter().enumerate() {
            here.push(i);
            paths(kid, here, out);
            here.pop();
        }
    }
    let mut current = expr.clone();
    'again: loop {
        let mut all = vec![];
        paths(&current, &mut vec![], &mut all);
        for path in all {
            let node = at(&mut current, &path).clone();
            let mut simpler: Vec<E> = node.kids().into_iter().cloned().collect();
            if !matches!(node, E::Lit(_)) {
                simpler.push(E::Lit(V::random(node.ty(), &mut Rng(1))));
            }
            for replacement in simpler {
                if replacement.ty() != node.ty() {
                    continue;
                }
                let mut candidate = current.clone();
                *at(&mut candidate, &path) = replacement;
                if !candidate.has_oversized_literal() && fails(&candidate) {
                    current = candidate;
                    continue 'again;
                }
            }
        }
        return current;
    }
}

fn expression_case(seed: u64) -> Result<bool, String> {
    let mut rng = Rng(seed);
    let constant = rng.chance(50);
    let vars: Vec<V> = (0..3)
        .map(|_| {
            let ty = rng.pick(&TYPES);
            V::random(ty, &mut rng)
        })
        .collect();
    let ty = rng.pick(&TYPES);
    let depth = 1 + rng.below(4);
    let expr = Gen {
        rng: &mut rng,
        vars: &vars,
        state: false,
        counters: 0,
        constant,
        mild: false,
    }
    .expr(ty, depth);
    let again = rng.0;
    let outcome = check_expression(&vars, &expr, &mut Rng(again));
    if let Err(message) = &outcome {
        let small = shrink(&expr, &|e| {
            check_expression(&vars, e, &mut Rng(again)).is_err()
        });
        let reduced = check_expression(&vars, &small, &mut Rng(again)).err();
        return Err(reduced.unwrap_or_else(|| message.clone()));
    }
    if let Some(broken) = break_types(&expr, &mut rng) {
        check_rejected(&vars, &broken, &mut rng)?;
    }
    check_aggregate(&mut rng)?;
    export_expression(seed, &vars, &expr)?;
    outcome
}

fn initial_state(rng: &mut Rng) -> Vec<V> {
    VARIABLES.map(|ty| V::random(ty, rng)).to_vec()
}

fn program_case(seed: u64) -> Result<bool, String> {
    let mut rng = Rng(seed ^ 0x5151);
    let vars = initial_state(&mut rng);
    let mut body = block(&mut rng, &vars, 3, 0);
    let outcome = check_program(&vars, &body, Some(seed));
    if outcome.is_ok() {
        check_violation(&vars, &body, &mut rng)?;
    }
    if let Err(mut message) = outcome.clone() {
        // Drop whole statements for as long as the failure stays.
        let mut i = 0;
        while i < body.len() {
            let mut shorter = body.clone();
            shorter.remove(i);
            match check_program(&vars, &shorter, None) {
                Err(reduced) => {
                    message = reduced;
                    body = shorter;
                }
                Ok(_) => i += 1,
            }
        }
        return Err(message);
    }
    outcome
}

fn machine_case(seed: u64) -> Result<bool, String> {
    let mut rng = Rng(seed ^ 0xa3a3);
    let vars = initial_state(&mut rng);
    let steps: Vec<Vec<S>> = (0..3).map(|_| block(&mut rng, &vars, 1, 0)).collect();
    let calls: Vec<(usize, bool)> = (0..12).map(|_| (rng.below(3), rng.chance(15))).collect();
    check_machine(&vars, &steps, &calls)
}

/// Argument of a call in a declaration program.
#[derive(Clone, Copy)]
enum P {
    Value(i64),
    Total,
    Field,
}

/// One statement of `Run` in a declaration program. `bool` picks `Cell` or `Other`.
#[derive(Clone, Copy)]
enum Call {
    Method(bool, P),
    Generic(bool, P),
    Interface(bool, P),
    /// The interface value keeps the field it was made with.
    Stored(P, P),
    Both(P, P),
    Each(P),
    Copy(bool, P),
    Walk(u8),
    Store(bool),
}

/// The bodies of the declared functions.
struct Declared {
    update: E,
    branch: E,
    first: E,
    second: E,
    other: E,
    pair: (E, E),
    factor: i64,
}

/// The values the reference computes with.
#[derive(Clone)]
struct Objects {
    a: i64,
    b: u8,
    s: &'static str,
    n: i64,
    total: i64,
}

impl Declared {
    fn random(rng: &mut Rng) -> Declared {
        let [int, byte, text] = [V::Int(1), V::Byte(1), V::Str("a")];
        let cell = [int.clone(), byte.clone(), text.clone(), int.clone()];
        let updated = [int.clone(), byte, text, int.clone(), int.clone()];
        let two = [int.clone(), int];
        let mut of = |vars: &[V], ty: Ty| {
            Gen {
                rng,
                vars,
                state: false,
                counters: 0,
                constant: false,
                mild: true,
            }
            .expr(ty, 3)
        };
        Declared {
            update: of(&cell, Ty::Int),
            branch: of(&updated, Ty::Bool),
            first: of(&updated, Ty::Int),
            second: of(&updated, Ty::Int),
            other: of(&two, Ty::Int),
            pair: (of(&two, Ty::Int), of(&two, Ty::Int)),
            factor: 1 + rng.below(9) as i64,
        }
    }

    fn source(&self) -> String {
        format!(
            "struct Cell {{\nint a;\nbyte b;\nstring s;\n}}\n\nstruct Other {{\nint n;\n}}\n\ninterface Shape {{\nGet(int p) int;\n}}\n\n\
             fn Cell::Get(self, int p) int {{\nint v0 = self.a;\nbyte v1 = self.b;\nstring v2 = self.s;\nint v3 = p;\nself.a = {};\nint v4 = self.a;\nif {} {{\nreturn {};\n}}\nreturn {};\n}}\n\n\
             fn Other::Get(self, int p) int {{\nint v0 = self.n;\nint v1 = p;\nreturn {};\n}}\n\n\
             fn Through[T Shape](T value, int p) int {{\nreturn value.Get(p);\n}}\n\n\
             fn Dynamic(Shape value, int p) int {{\nreturn value.Get(p);\n}}\n\n\
             fn Both(int v0, int v1) (int, int) {{\nreturn {}, {};\n}}\n\n\
             fn Walk(int n, int sum) int {{\nif n <= 0 {{\nreturn sum;\n}}\nreturn Walk(n - 1, sum % 1000 * {} % 1000 + n);\n}}\n\n",
            self.update.emit(0),
            self.branch.emit(0),
            self.first.emit(0),
            self.second.emit(0),
            self.other.emit(0),
            self.pair.0.emit(0),
            self.pair.1.emit(0),
            self.factor
        )
    }

    fn get(&self, cell: bool, o: &Objects, p: i64) -> Result<i64, ()> {
        let mut env = Env::default();
        if !cell {
            env.vars = vec![V::Int(o.n), V::Int(p)];
            return self.other.eval(&env).map(int);
        }
        env.vars = vec![V::Int(o.a), V::Byte(o.b), V::Str(o.s), V::Int(p)];
        let updated = self.update.eval(&env)?;
        env.vars.push(updated);
        if self.branch.eval(&env)? == V::Bool(true) {
            self.first.eval(&env).map(int)
        } else {
            self.second.eval(&env).map(int)
        }
    }

    fn run(&self, call: Call, o: &mut Objects) -> Result<(), ()> {
        let mix = |total: i64, value: i64| total % 1000 + value % 1000;
        let value = |p: P, o: &Objects| match p {
            P::Value(n) => n,
            P::Total => o.total,
            P::Field => o.a,
        };
        match call {
            Call::Method(cell, p) | Call::Generic(cell, p) | Call::Interface(cell, p) => {
                let got = self.get(cell, o, value(p, o))?;
                o.total = mix(o.total, got);
            }
            Call::Stored(field, p) => {
                let before = o.clone();
                o.a = value(field, o);
                let got = self.get(true, &before, value(p, o))?;
                o.total = mix(o.total, got);
            }
            Call::Both(x, y) => {
                let env = Env {
                    vars: vec![V::Int(value(x, o)), V::Int(value(y, o))],
                    ..Env::default()
                };
                let first = int(self.pair.0.eval(&env)?);
                let second = int(self.pair.1.eval(&env)?);
                o.total = mix(mix(o.total, first), second);
            }
            Call::Each(p) => {
                for cell in [true, false] {
                    let got = self.get(cell, o, value(p, o))?;
                    o.total = mix(o.total, got);
                }
            }
            Call::Copy(cell, p) => {
                let mut copy = o.clone();
                if cell {
                    copy.a = value(p, o);
                } else {
                    copy.n = value(p, o);
                }
                let got = self.get(cell, &copy, value(p, o))?;
                o.total = mix(o.total, got);
            }
            Call::Walk(depth) => {
                let mut sum = o.total;
                for n in (1..=i64::from(depth)).rev() {
                    sum = sum % 1000 * self.factor % 1000 + n;
                }
                o.total = mix(o.total, sum);
            }
            Call::Store(cell) => {
                if cell {
                    o.a = o.total;
                } else {
                    o.n = o.total;
                }
            }
        }
        Ok(())
    }
}

fn write_call(call: Call, n: usize) -> String {
    let p = |p: P| match p {
        P::Value(n) => n.to_string(),
        P::Total => "total".into(),
        P::Field => "c.a".into(),
    };
    let add = |value: String| format!("total = total % 1000 + {value} % 1000;\n");
    let object = |cell| if cell { "c" } else { "o" };
    let name = |cell| if cell { "Cell" } else { "Other" };
    match call {
        Call::Method(cell, x) => add(format!("{}.Get({})", object(cell), p(x))),
        Call::Generic(cell, x) => add(format!(
            "Through[{}]({}, {})",
            name(cell),
            object(cell),
            p(x)
        )),
        Call::Interface(cell, x) => add(format!("Dynamic(Shape({}), {})", object(cell), p(x))),
        Call::Stored(field, x) => format!(
            "Shape s{n} = Shape(c);\nc.a = {};\n{}",
            p(field),
            add(format!("s{n}.Get({})", p(x)))
        ),
        Call::Both(x, y) => format!(
            "int q{n}, int r{n} = Both({}, {});\n{}{}",
            p(x),
            p(y),
            add(format!("q{n}")),
            add(format!("r{n}"))
        ),
        // The argument is read again in every round, like in the reference.
        Call::Each(x) => format!(
            "Shape[] all{n} = Shape[]{{Shape(c), Shape(o)}};\nfor int i{n}, Shape item{n} = range all{n} {{\n{}}}\n",
            add(format!("item{n}.Get({})", p(x)))
        ),
        Call::Copy(cell, x) => format!(
            "{} d{n} = {};\nd{n}.{} = {};\n{}",
            name(cell),
            object(cell),
            if cell { "a" } else { "n" },
            p(x),
            add(format!("d{n}.Get({})", p(x)))
        ),
        Call::Walk(depth) => add(format!("Walk({depth}, total)")),
        Call::Store(cell) => format!(
            "{}.{} = total;\n",
            object(cell),
            if cell { "a" } else { "n" }
        ),
    }
}

/// Declarations that each break one rule, added to a valid program.
const BAD_DECLARATIONS: [&str; 18] = [
    "fn Bad(bool b) int {\nif b {\nreturn 1;\n}\n}",
    "fn Bad() int {\n}",
    "fn Bad() {\nreturn 1;\n}",
    "fn Bad() int {\nreturn \"a\";\n}",
    "fn Bad() int {\nfor {\nbreak;\n}\n}",
    "fn Bad(int x) int {\nswitch x {\ncase 1:\nreturn 1;\ndefault:\nx = 2;\n}\n}",
    "fn Cell::Get(self, int p) int {\nreturn p;\n}",
    "fn Walk(int n, int sum) int {\nreturn sum;\n}",
    "struct Cell {\nint a;\n}",
    "struct Knot {\nKnot next;\n}",
    "fn Bad(Cell c) int {\nreturn c.missing;\n}",
    "fn Bad(Cell c) int {\nreturn c.Missing();\n}",
    "fn Bad() int {\nreturn Through[int](1, 1);\n}",
    "fn Bad() Shape {\nreturn Shape(1);\n}",
    "fn Bad(Cell c) int {\nreturn c.Get();\n}",
    "fn Bad(Cell c) int {\nreturn c.Get(\"a\");\n}",
    "const int Loops = Loops + 1;",
    "state int wrong = Walk(1, 1);",
];

fn declaration_case(seed: u64) -> Result<bool, String> {
    let mut rng = Rng(seed ^ 0x3c3c);
    let declared = Declared::random(&mut rng);
    let start = Objects {
        a: int(V::mild(Ty::Int, &mut rng)),
        b: 1 + rng.below(4) as u8,
        s: rng.pick(&STRINGS),
        n: int(V::mild(Ty::Int, &mut rng)),
        total: 0,
    };
    let argument = |rng: &mut Rng| match rng.below(4) {
        0 => P::Total,
        1 => P::Field,
        _ => P::Value(rng.below(12) as i64 - 2),
    };
    let calls: Vec<Call> = (0..1 + rng.below(8))
        .map(|_| {
            let cell = rng.chance(60);
            match rng.below(9) {
                0 => Call::Method(cell, argument(&mut rng)),
                1 => Call::Generic(cell, argument(&mut rng)),
                2 => Call::Interface(cell, argument(&mut rng)),
                3 => Call::Stored(argument(&mut rng), argument(&mut rng)),
                4 => Call::Both(argument(&mut rng), argument(&mut rng)),
                5 => Call::Each(argument(&mut rng)),
                6 => Call::Copy(cell, argument(&mut rng)),
                7 => Call::Walk(rng.below(20) as u8),
                _ => Call::Store(cell),
            }
        })
        .collect();
    let mut objects = start.clone();
    let outcome = calls
        .iter()
        .try_for_each(|&call| declared.run(call, &mut objects));

    let mut source = format!(
        "{PRELUDE}{}export fn Run() (int, int, int) {{\nCell c = Cell{{a: {}, b: byte({}), s: {}}};\nOther o = Other({});\nint total = 0;\n",
        declared.source(),
        start.a,
        start.b,
        V::Str(start.s).literal(),
        start.n
    );
    for (n, &call) in calls.iter().enumerate() {
        source.push_str(&write_call(call, n));
    }
    source.push_str("return total, c.a, o.n;\n}\n");
    if outcome.is_ok() {
        source.push_str(&format!(
            "\nexport fn Check() bool {{\nint x, int y, int z = Run();\nreturn x == {} && y == {} && z == {};\n}}\n",
            objects.total, objects.a, objects.n
        ));
    }
    let fail = |message: String| format!("{message}\n{source}");
    let bytes = valid(&source).map_err(fail)?;
    let actual = machine(&bytes)?.invoke("Run", &[]);
    match (&actual, outcome) {
        (Ok(Some(Value::Tuple(_, parts))), Ok(()))
            if parts.len() == 3
                && matches!(
                    (&parts[0], &parts[1], &parts[2]),
                    (Value::Int(x), Value::Int(y), Value::Int(z))
                        if (*x, *y, *z) == (objects.total, objects.a, objects.n)
                ) =>
        {
            let checked = machine(&bytes)?.invoke("Check", &[]);
            if checked != Ok(Some(Value::Bool(true))) {
                return Err(fail(format!("Check() gives {checked:?}")));
            }
        }
        (Err(_), Err(())) => {}
        _ => {
            return Err(fail(format!(
                "VM gives {actual:?}, reference {outcome:?} with {} {} {}",
                objects.total, objects.a, objects.n
            )))
        }
    }
    export(&format!("declaration-{seed}"), &bytes, outcome.is_err())?;
    let bad = rng.pick(&BAD_DECLARATIONS);
    if compile(&format!("{source}\n{bad}\n")).is_ok() {
        return Err(format!("bad declaration accepted: {bad}\n{source}"));
    }
    Ok(outcome.is_err())
}

#[path = "grammar_fuzz/components.rs"]
mod components;
#[path = "grammar_fuzz/tasks.rs"]
mod tasks;
#[path = "grammar_fuzz/timers.rs"]
mod timers;

/// Runs the cases on all cores and reports the failing seeds.
fn fuzz(name: &str, case: fn(u64) -> Result<bool, String>) {
    let number = |variable: &str| {
        std::env::var(variable)
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
    };
    let first = number("NEXA_FUZZ_SEED").unwrap_or(1);
    let cases = number("NEXA_FUZZ_CASES")
        .unwrap_or(300)
        .clamp(1, 10_000_000);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    let failures: Mutex<Vec<(u64, String)>> = Mutex::new(vec![]);
    let messages: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/target/fuzz-failures");
    let stopped = AtomicU64::new(0);
    std::thread::scope(|scope| {
        for thread in 0..threads.min(cases) {
            let (failures, messages, stopped) = (&failures, &messages, &stopped);
            scope.spawn(move || {
                for index in (thread..cases).step_by(threads as usize) {
                    let seed = first.wrapping_add(index);
                    let outcome = catch_unwind(AssertUnwindSafe(|| case(seed)))
                        .unwrap_or_else(|_| Err("the compiler or VM panicked".into()));
                    if outcome == Ok(true) {
                        stopped.fetch_add(1, Ordering::Relaxed);
                    }
                    if let Err(message) = outcome {
                        // One report for each kind of failure.
                        let kind: String = message
                            .lines()
                            .next()
                            .unwrap_or_default()
                            .chars()
                            .filter(|c| !c.is_ascii_digit())
                            .take(70)
                            .collect();
                        if messages.lock().unwrap().insert(kind) {
                            // Saved at once, so that a long run can be read early.
                            let _ = std::fs::create_dir_all(directory);
                            let _ =
                                std::fs::write(format!("{directory}/{name}-{seed}.txt"), &message);
                            failures.lock().unwrap().push((seed, message));
                        }
                        if messages.lock().unwrap().len() >= 8 {
                            return;
                        }
                    }
                }
            });
        }
    });
    println!(
        "{name}: {cases} cases from seed {first}, {} stop with a runtime error",
        stopped.load(Ordering::Relaxed)
    );
    let failures = failures.into_inner().unwrap();
    if failures.is_empty() {
        return;
    }
    let mut report = String::new();
    for (seed, message) in &failures {
        report.push_str(&format!(
            "\n--- {name}: NEXA_FUZZ_SEED={seed} NEXA_FUZZ_CASES=1\n{message}\n"
        ));
    }
    panic!("{} kinds of failure{report}", failures.len());
}

#[test]
fn generated_expressions() {
    fuzz("expressions", expression_case);
}

#[test]
fn generated_programs() {
    fuzz("programs", program_case);
}

#[test]
fn generated_declarations() {
    fuzz("declarations", declaration_case);
}

#[test]
fn generated_events_and_tasks() {
    fuzz("tasks", tasks::case);
}

#[test]
fn generated_timers() {
    fuzz("timers", timers::case);
}

#[test]
fn generated_components() {
    fuzz("components", components::case);
}

#[test]
fn generated_state_machines() {
    fuzz("machines", machine_case);
}
