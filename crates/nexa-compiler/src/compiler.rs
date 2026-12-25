//! First executable Nexa language subset. All source files share one namespace.
//!
//! The lexer separates source code from UI text and embedded expressions.
//! The parser builds declarations and expression trees; the generator resolves
//! types and emits bounded bytecode for later validation and execution.
use crate::*;
#[cfg(not(feature = "without-assembly"))]
#[path = "assembly.rs"]
pub mod assembly;
#[cfg(feature = "without-assembly")]
pub mod assembly {
    use super::*;
    pub fn compile(
        _sources: &[&str],
        _library: bool,
        _identity: Option<&str>,
        _libraries: &[(String, Vec<u8>)],
        _registry: &contracts::Registry,
        _version: Option<LibraryVersion>,
    ) -> Result<Module> {
        Err("feature disabled by compiler profile: assembly".into())
    }
    pub fn compile_for_target(
        sources: &[&str],
        library: bool,
        identity: Option<&str>,
        libraries: &[(String, Vec<u8>)],
        registry: &contracts::Registry,
        version: Option<LibraryVersion>,
        _wasm_target: bool,
    ) -> Result<Module> {
        compile(sources, library, identity, libraries, registry, version)
    }
    pub(super) fn descriptor_name(_p: &mut Parser) -> Result<String> {
        Err("feature disabled by compiler profile: assembly".into())
    }
    pub(super) fn inline_instruction(_g: &mut Generator<'_, '_>, _source: &str) -> Result<Op> {
        Err("feature disabled by compiler profile: assembly".into())
    }
}
#[path = "directives.rs"]
mod directives;
#[path = "foreign.rs"]
pub mod foreign;
#[path = "formatter.rs"]
pub mod formatter;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
/// Lexical token spanning code, UI markup and embedded text.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Word(String),
    Num(i64),
    /// 9223372036854775808, valid only directly after a minus sign.
    MinInt,
    Float(String),
    Str(String),
    Text(String),
    Directive(String),
    Sym(&'static str),
    End,
}
/// The token as it is written, for error messages.
impl std::fmt::Display for Tok {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let short = |text: &str| -> String {
            match text.char_indices().nth(24) {
                Some((end, _)) => format!("{}…", &text[..end]),
                None => text.into(),
            }
        };
        match self {
            Self::Word(word) => write!(out, "`{}`", short(word)),
            Self::Num(n) => write!(out, "`{n}`"),
            Self::MinInt => write!(out, "`{}`", i64::MIN.unsigned_abs()),
            Self::Float(n) => write!(out, "`{}`", short(n)),
            Self::Str(text) => write!(out, "the string {:?}", short(text)),
            Self::Text(text) => write!(out, "the text {:?}", short(text)),
            Self::Directive(text) => write!(out, "`#{}`", short(text)),
            Self::Sym(symbol) => write!(out, "`{symbol}`"),
            Self::End => out.write_str("the end of the file"),
        }
    }
}
/// Where a statement or view element was written, for error messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct At {
    /// Number of the source file when there are several, else 0.
    source: u32,
    /// Line in that file, or 0 if unknown.
    line: u32,
}
impl At {
    /// Puts the position in front of an error that does not have one yet.
    fn locate(self, error: String) -> String {
        if self.line == 0 || error.starts_with("line ") || error.starts_with("source ") {
            return error;
        }
        match self.source {
            0 => format!("line {}: {error}", self.line),
            source => format!("source {source}, line {}: {error}", self.line),
        }
    }
}
/// Names the source file of an error, when there are several.
fn in_source(source: u32, error: String) -> String {
    match (source, error.starts_with("line ")) {
        (0, _) => error,
        (_, true) => format!("source {source}, {error}"),
        (_, false) => format!("source {source}: {error}"),
    }
}
/// Puts the paths of the sources, in the order they were compiled, in place of the
/// source number of a compiler error: `path:line: message`.
pub fn name_sources(error: &str, paths: &[impl AsRef<str>]) -> String {
    let number = |text: &str| -> Option<(usize, usize)> {
        let length = text.bytes().take_while(u8::is_ascii_digit).count();
        Some((text[..length].parse().ok()?, length))
    };
    let mut rest = error;
    let mut path = match paths {
        [only] => Some(only.as_ref()),
        _ => None,
    };
    if let Some(after) = rest.strip_prefix("source ") {
        if let Some((index, length)) = number(after) {
            let named = index.checked_sub(1).and_then(|i| paths.get(i));
            if let Some(named) = named {
                if let Some(message) = after[length..].strip_prefix(": ") {
                    return format!("{}: {message}", named.as_ref());
                }
                if let Some(located) = after[length..].strip_prefix(", ") {
                    path = Some(named.as_ref());
                    rest = located;
                }
            }
        }
    }
    let line = rest.strip_prefix("line ").and_then(|after| {
        let (line, length) = number(after)?;
        Some((line, after[length..].strip_prefix(": ")?))
    });
    match (path, line) {
        (Some(path), Some((line, message))) => format!("{path}:{line}: {message}"),
        _ => error.into(),
    }
}
/// Lexer mode controlling the interpretation of code and UI source bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Code,
    Root,
    Tag,
    Content,
    TagExpr,
    ContentExpr,
    AfterRoot,
}
/// Tokenizes Nexa source `src` (`&str`) into `Result<Vec<Tok>>`, including a final end marker.
/// Switches lexical modes between code, UI tags, text and embedded expressions. Rejects invalid
/// identifiers, numeric or string literals, unknown bytes and token, text or nesting limits.
/// Does not modify the source.
fn lex(src: &str) -> Result<Vec<Tok>> {
    lex_mode(src, false)
}
fn lex_mode(src: &str, assembly: bool) -> Result<Vec<Tok>> {
    lex_into(src, assembly, &mut 0, &mut Vec::new())
}
/// As `lex_mode`, with the line of every token. An error names its line.
fn lex_lines(src: &str, assembly: bool) -> Result<(Vec<Tok>, Vec<u32>)> {
    let (mut line, mut lines) = (1, Vec::new());
    match lex_into(src, assembly, &mut line, &mut lines) {
        Ok(tokens) => Ok((tokens, lines)),
        Err(error) => Err(format!("line {line}: {error}")),
    }
}
/// The lexer. `lines` receives the line of each token; `line` is the one being read.
fn lex_into(src: &str, assembly: bool, line: &mut u32, lines: &mut Vec<u32>) -> Result<Vec<Tok>> {
    let b = src.as_bytes();
    // A byte order mark in front of NexaAssembly; NX sources lose it in `fmt`.
    let mut i = if src.starts_with('\u{feff}') { 3 } else { 0 };
    let mut out = Vec::new();
    let mut mode = Mode::Code;
    let mut nesting = 0usize;
    let mut braces = 0usize;
    let mut closing = false;
    // How far the lines have been counted.
    let mut counted = 0;
    while i < b.len() {
        // The tokens added so far began where the previous round did.
        lines.resize(out.len(), *line);
        *line += b[counted..i].iter().filter(|&&b| b == b'\n').count() as u32;
        counted = i;
        let c = b[i];
        // Text inside a view is data, never lexed as program code or HTML attributes.
        if mode == Mode::Content {
            if c == b'<' {
                closing = b.get(i + 1) == Some(&b'/');
                out.push(Tok::Sym("<"));
                mode = Mode::Tag;
                i += 1;
                continue;
            }
            if c == b'{' {
                out.push(Tok::Sym("{"));
                // Switch back to expression tokenization only for explicitly delimited
                // bindings.
                mode = Mode::ContentExpr;
                braces = 1;
                i += 1;
                continue;
            }
            let start = i;
            while i < b.len() && b[i] != b'<' && b[i] != b'{' {
                i += 1;
            }
            let raw = &src[start..i];
            if !raw.trim().is_empty() {
                let raw = if raw.contains('\n') { raw.trim() } else { raw };
                out.push(Tok::Text(raw.into()));
            }
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if mode == Mode::Root {
            if c != b'<' {
                return Err("view requires a single root component".into());
            }
            closing = b.get(i + 1) == Some(&b'/');
            out.push(Tok::Sym("<"));
            mode = Mode::Tag;
            i += 1;
            continue;
        }
        if mode == Mode::AfterRoot {
            if c != b'}' {
                return Err("expected end of view".into());
            }
            out.push(Tok::Sym("}"));
            mode = Mode::Code;
            i += 1;
            continue;
        }
        if !assembly && b.get(i..i + 3) == Some(b"/**") {
            let end = src[i + 3..]
                .find("**/")
                .ok_or("unterminated Nexa comment")?;
            i += 3 + end + 3;
            continue;
        }
        if !assembly && (b.get(i..i + 2) == Some(b"//") || b.get(i..i + 2) == Some(b"/*")) {
            return Err("Nexa comments require /** ... **/".into());
        }
        if assembly && b.get(i..i + 2) == Some(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if !assembly && mode == Mode::Code && c == b'#' {
            let start = i + 1;
            i = src[i..].find('\n').map_or(b.len(), |n| i + n);
            out.push(Tok::Directive(src[start..i].trim().to_owned()));
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            i += 1;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let s = &src[start..i];
            if !valid_name(s) {
                return Err("identifier limit".into());
            }
            out.push(Tok::Word(s.into()));
            continue;
        }
        if c == b'@' && mode == Mode::Code {
            out.push(Tok::Sym("@"));
            i += 1;
            while b.get(i).is_some_and(u8::is_ascii_whitespace) {
                i += 1;
            }
            if !assembly
                && b[i..].starts_with(b"use")
                && !b
                    .get(i + 3)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
            {
                out.push(Tok::Word("use".into()));
                i += 3;
                continue;
            }
            let start = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if i == start || b.get(i) != Some(&b'.') {
                return Err("expected NSI symbol version major.minor".into());
            }
            i += 1;
            let minor = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if i == minor {
                return Err("expected NSI minor version".into());
            }
            out.push(Tok::Str(src[start..i].into()));
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let mut floating = false;
            if b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
                floating = true;
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if matches!(b.get(i), Some(b'e' | b'E')) {
                floating = true;
                i += 1;
                if matches!(b.get(i), Some(b'+' | b'-')) {
                    i += 1;
                }
                let digits = i;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                if digits == i {
                    return Err("invalid exponent".into());
                }
            }
            if floating {
                out.push(Tok::Float(src[start..i].to_owned()));
            } else {
                let magnitude: u64 = src[start..i].parse().map_err(|_| "integer out of range")?;
                out.push(match i64::try_from(magnitude) {
                    Ok(value) => Tok::Num(value),
                    Err(_) if magnitude == i64::MIN.unsigned_abs() => Tok::MinInt,
                    Err(_) => return Err("integer out of range".into()),
                });
            }
            continue;
        }
        if c == b'"' {
            i += 1;
            let mut s = String::new();
            loop {
                let ch = src[i..].chars().next().ok_or("unterminated string")?;
                i += ch.len_utf8();
                if ch == '"' {
                    break;
                }
                if ch == '\\' {
                    let escaped = src[i..].chars().next().ok_or("unterminated escape")?;
                    i += escaped.len_utf8();
                    s.push(match escaped {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        '\\' => '\\',
                        '"' => '"',
                        _ => return Err("invalid string escape".into()),
                    });
                } else {
                    s.push(ch);
                }
            }
            out.push(Tok::Str(s));
            continue;
        }
        let mut found = false;
        for s in [
            "...", "::", ":=", "==", "!=", "<=", ">=", "&&", "||", "++", "--", "(", ")", "{", "}",
            ",", ";", ".", "=", "+", "-", "*", "/", "%", "!", "<", ">", ":", "[", "]", "?",
        ] {
            if b[i..].starts_with(s.as_bytes()) {
                match mode {
                    Mode::Code
                        if !assembly
                            && s == "{"
                            && matches!(out.last(), Some(Tok::Word(w)) if w == "viewnml") =>
                    {
                        mode = Mode::Root;
                        nesting = 0;
                    }
                    Mode::Tag if s == "{" => {
                        mode = Mode::TagExpr;
                        braces = 1;
                    }
                    Mode::Tag if s == ">" => {
                        if closing {
                            nesting = nesting.checked_sub(1).ok_or("unexpected closing tag")?;
                        } else if out.last() != Some(&Tok::Sym("/")) {
                            nesting += 1;
                        }
                        mode = if nesting == 0 {
                            Mode::AfterRoot
                        } else {
                            Mode::Content
                        };
                    }
                    Mode::TagExpr | Mode::ContentExpr => {
                        if s == "{" {
                            braces += 1;
                        } else if s == "}" {
                            braces -= 1;
                            if braces == 0 {
                                mode = if mode == Mode::TagExpr {
                                    Mode::Tag
                                } else {
                                    Mode::Content
                                };
                            }
                        }
                    }
                    _ => {}
                }
                out.push(Tok::Sym(s));
                i += s.len();
                found = true;
                break;
            }
        }
        if !found {
            return Err(match src.get(i..).and_then(|rest| rest.chars().next()) {
                Some(c) => format!("unexpected character {c:?}"),
                None => format!("unexpected byte at {i}"),
            });
        }
    }
    out.push(Tok::End);
    // The end belongs to the last line that holds something.
    lines.resize(out.len(), *line);
    Ok(out)
}
#[derive(Clone, Debug)]
enum Expr {
    Method(Box<Expr>, String, Vec<Expr>),
    GenericCall(String, Vec<Type>, Vec<Expr>),
    Tuple(Vec<Expr>),
    Await(Box<Expr>),
    Val(Value),
    FloatLiteral(String),
    Name(String),
    Call(Option<String>, String, Vec<Expr>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Text(Vec<Expr>),
    Choice(Box<Expr>, Box<Expr>, Box<Expr>),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    SliceEnd(Box<Expr>, Box<Expr>),
    AppendSpread(Box<Expr>, Box<Expr>),
    Aggregate(Type, Vec<Expr>),
    /// A named-field struct literal; generic structs carry their type arguments.
    Record(Type, Vec<(String, Expr)>),
    None(Type),
}
#[derive(Clone, Debug)]
enum Stmt {
    Break,
    Continue,
    Registry(BTreeMap<String, NsiFunction>, BTreeMap<String, NsiEvent>),
    InlineOpcode(String),
    Emit(String, Vec<Expr>),
    InstanceEmit(String, String, Vec<Expr>),
    InstanceSubscribe(String, String, String),
    Const(String, Option<Type>, Expr),
    Range(Vec<(String, Type)>, Expr, Vec<Statement>),
    Loop(
        Vec<Statement>,
        Expr,
        Vec<Statement>,
        Vec<Statement>,
        nexa::execution::LoopKind,
    ),
    Switch(Expr, Vec<(Vec<Expr>, Vec<Statement>)>, Vec<Statement>),
    MultiLet(Vec<(String, Type)>, Expr),
    MultiSet(Vec<String>, Expr),
    Defer(Expr),
    Let(String, Type, Option<Expr>),
    Set(String, Expr),
    Assign(Expr, Expr),
    Eval(Expr),
    Return(Option<Expr>),
    /// The branches with a condition and the last `else`.
    If(Vec<Branch>, Vec<Statement>),
}
/// Where a branch of an `if` starts, its condition and its statements.
type Branch = (At, Expr, Vec<Statement>);
/// A statement and where it was written.
#[derive(Clone, Debug)]
struct Statement {
    at: At,
    what: Stmt,
}
/// Statements the compiler writes itself have no position.
impl From<Stmt> for Statement {
    fn from(what: Stmt) -> Self {
        Self {
            at: At::default(),
            what,
        }
    }
}
#[derive(Clone, Debug)]
struct Decl {
    /// Where the declaration starts.
    at: At,
    name: String,
    method: Option<String>,
    generic: Vec<(String, String)>,
    exported: bool,
    asynchronous: bool,
    params: Vec<(String, Type)>,
    result: Option<Type>,
    body: Vec<Statement>,
}
#[derive(Clone, Debug)]
struct UiNode {
    /// Where the element starts.
    at: At,
    component: String,
    sensitive: bool,
    slot: Option<String>,
    properties: Vec<(String, Expr)>,
    #[allow(clippy::type_complexity)]
    events: Vec<(String, String, Option<Vec<Expr>>, Vec<(usize, bool)>)>,
    conditions: Vec<Expr>,
    twoway: Vec<(String, String, Expr)>,
    children: Vec<UiNode>,
}
#[derive(Clone, Debug)]
struct StateDecl {
    at: At,
    name: String,
    ty: Type,
    initial: Expr,
    storage: Storage,
}
#[derive(Default)]
struct ComponentAst {
    virtual_component: bool,
    name: String,
    exported: bool,
    props: Vec<(String, Type)>,
    slots: Vec<String>,
    events: Vec<(String, Vec<Type>)>,
    states: Vec<StateDecl>,
    functions: Vec<Decl>,
    computed: BTreeMap<String, Expr>,
    timers: Vec<(String, u32, bool)>,
    view: Option<UiNode>,
    source_view_feature: u8,
}
#[derive(Clone, Debug)]
struct ModuleEventDecl {
    name: String,
    args: Vec<Type>,
    handler: Option<String>,
    exported: bool,
}
/** A `#dynlib` declaration: the public function `name` of a library that `LoadLib`
loads, in the given version or its default one, and the signature the program expects. **/
#[derive(Clone, Debug)]
struct DynFunction {
    name: String,
    version: Option<SymbolVersion>,
    signature: Signature,
}

/** Reads `major.minor` without leading zeros. **/
fn symbol_version(text: &str) -> Option<SymbolVersion> {
    let part = |s: &str| {
        (!s.is_empty()
            && s.bytes().all(|b| b.is_ascii_digit())
            && (s.len() == 1 || !s.starts_with('0')))
        .then(|| s.parse().ok())
        .flatten()
    };
    let (major, minor) = text.split_once('.')?;
    Some(SymbolVersion {
        major: part(major)?,
        minor: part(minor)?,
    })
}

/** One `[version]` group: name, position, `default` and version, keyed by kind and target. **/
type VersionGroups<'a> = BTreeMap<(bool, bool, String), Vec<(String, &'a At, bool, SymbolVersion)>>;

/** Turns the `[version ...]` and `[variants ...]` lines into public names and versions.
 * A public name with one version is its default; with several, exactly one must say
 * `default`. A declaration without `[version]` keeps its own name at version 1.0. **/
fn export_contracts(ast: &Ast, library: bool) -> Result<crate::export_config::ContractConfig> {
    use crate::export_config::ContractBinding;
    let mut config = crate::export_config::ContractConfig::default();
    if ast.export_attributes.is_empty() {
        return Ok(config);
    }
    if !library {
        let at = &ast.export_attributes[0].at;
        return Err(at.locate("[version] and [variants] are only valid in libraries".into()));
    }
    let mut seen = BTreeSet::new();
    let mut groups: VersionGroups = BTreeMap::new();
    for attribute in &ast.export_attributes {
        if !seen.insert((
            attribute.kind == ExportKind::Function,
            attribute.target.clone(),
        )) {
            return Err(attribute.at.locate(format!(
                "{} has more than one group of [version] lines",
                attribute.target
            )));
        }
        let (name, version, default) = match &attribute.version {
            Some((name, version, default)) => (
                name.clone().unwrap_or_else(|| attribute.target.clone()),
                *version,
                *default,
            ),
            None => (attribute.target.clone(), SymbolVersion::INITIAL, true),
        };
        let function = attribute.kind == ExportKind::Function;
        let component = attribute.kind == ExportKind::Component;
        groups
            .entry((function, component, name))
            .or_default()
            .push((attribute.target.clone(), &attribute.at, default, version));
        if let Some(variants) = &attribute.variants {
            config
                .interface_variants
                .insert(attribute.target.clone(), variants.clone());
        }
    }
    for ((function, component, name), members) in groups {
        let first = members[0].1;
        let plain = if function {
            ast.functions.iter().any(|f| {
                f.exported
                    && f.method.is_none()
                    && f.name == name
                    && !seen.contains(&(true, f.name.clone()))
            })
        } else if component {
            ast.components
                .iter()
                .any(|c| c.exported && c.name == name && !seen.contains(&(false, c.name.clone())))
        } else {
            ast.public_types.contains(&name) && !seen.contains(&(false, name.clone()))
        };
        if plain {
            return Err(first.locate(format!(
                "{name} is exported without [version] and also with it; give each a [version] line"
            )));
        }
        let mut versions = BTreeSet::new();
        for member in &members {
            if !versions.insert(member.3) {
                return Err(member
                    .1
                    .locate(format!("{name}@{} is exported twice", member.3)));
            }
        }
        let defaults = members.iter().filter(|m| m.2).count();
        if members.len() > 1 && defaults != 1 {
            return Err(first.locate(format!(
                "{name} has several versions; exactly one [version] line needs default"
            )));
        }
        for (target, _, default, version) in &members {
            let binding = ContractBinding {
                name: name.clone(),
                version: *version,
                default: *default || members.len() == 1,
            };
            let table = if function {
                &mut config.functions
            } else if component {
                &mut config.components
            } else {
                &mut config.types
            };
            table.insert(target.clone(), binding);
        }
    }
    Ok(config)
}

/** The hidden module state that holds the function `ResolveFromLib` found for `alias`. **/
fn dynlib_state(alias: &str) -> String {
    format!("_nexa_dynlib_{alias}")
}

/** What kind of declaration a `[version ...]` or `[variants ...]` line stands above. **/
#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportKind {
    Function,
    Type,
    Interface,
    Component,
}

/** The `[version ...]` and `[variants ...]` lines above one exported declaration. **/
struct ExportAttribute {
    kind: ExportKind,
    /** The name of the declaration in the source. **/
    target: String,
    at: At,
    /** Public name (`None`: the source name), version and whether it is the default. **/
    version: Option<(Option<String>, SymbolVersion, bool)>,
    variants: Option<Vec<String>>,
}

#[derive(Default)]
struct Ast {
    export_attributes: Vec<ExportAttribute>,
    module_events: Vec<ModuleEventDecl>,
    struct_events: BTreeMap<String, Vec<nexa::execution::StructEvent>>,
    generic_struct_event_params: BTreeMap<String, Vec<(String, String)>>,
    specializations: Vec<(String, Vec<Type>)>,
    public_types: BTreeSet<String>,
    #[allow(clippy::type_complexity)]
    imported_interfaces: BTreeMap<String, Vec<(String, Vec<Type>, Option<Type>)>>,
    constants: Vec<(String, Option<Type>, Expr)>,
    #[allow(clippy::type_complexity)]
    interfaces: BTreeMap<String, Vec<(String, Vec<Type>, Option<Type>)>>,
    imports: BTreeMap<String, String>,
    nsi_functions: BTreeMap<String, NsiFunction>,
    nsi_events: BTreeMap<String, NsiEvent>,
    /** Functions of libraries loaded while the program runs, by their `#dynlib` alias. **/
    dynlib_functions: BTreeMap<String, DynFunction>,
    /** What `#registry` declares about the host; types are resolved later. **/
    host_functions: Vec<HostFunction>,
    host_events: Vec<contracts::HostEvent>,
    host_components: Vec<contracts::Component>,
    states: Vec<StateDecl>,
    functions: Vec<Decl>,
    types: BTreeMap<String, Type>,
    components: Vec<ComponentAst>,
    /// Where module-level types and constants were declared, for errors.
    declared_at: BTreeMap<String, At>,
}
impl Ast {
    /// Puts the position of the declaration `name` in front of an error about it.
    fn located(&self, name: &str, error: String) -> String {
        self.declared_at
            .get(name)
            .map_or_else(|| error.clone(), |at| at.locate(error.clone()))
    }
}
/// Token cursor for source parsing.
struct Parser {
    t: Vec<Tok>,
    p: usize,
    instance_handlers: Vec<Decl>,
    instance_handler_prefix: usize,
    disabled_features: Vec<String>,
    /// Number of the source file when there are several, else 0.
    source: u32,
    /// The line of every token; empty where positions are not reported.
    lines: Vec<u32>,
}
impl Parser {
    /// Where the next token is.
    fn here(&self) -> At {
        At {
            source: self.source,
            line: self.lines.get(self.p).copied().unwrap_or(0),
        }
    }
    /// Where the last token read is, which is what an error is about or follows.
    fn last_read(&self) -> At {
        At {
            source: self.source,
            line: self
                .lines
                .get(self.p.saturating_sub(1))
                .copied()
                .unwrap_or(0),
        }
    }
    fn require_feature(&self, name: &str) -> Result<()> {
        features::require_compiler_feature(&self.disabled_features, name)
    }
    /// Returns `&Tok` for the current cursor position, or the end sentinel if the position is
    /// outside the token list. Does not advance the parser.
    fn peek(&self) -> &Tok {
        self.t.get(self.p).unwrap_or(&Tok::End)
    }
    /// Returns the current token (`Tok`) by cloning it. Advances the cursor unless the token is
    /// the end sentinel.
    fn next(&mut self) -> Tok {
        let t = self.peek().clone();
        if t != Tok::End {
            self.p += 1;
        }
        t
    }
    /// Consumes the next token only if it is the symbol `s` (`&str`).
    ///
    /// Returns `bool` indicating a match; leaves the cursor unchanged on a mismatch.
    fn sym(&mut self, s: &str) -> bool {
        if matches!(self.peek(), Tok::Sym(x) if *x == s) {
            self.next();
            true
        } else {
            false
        }
    }
    /// Consumes the next token only if it is the word `s` (`&str`).
    ///
    /// Returns `bool` indicating a match; leaves the cursor unchanged otherwise.
    fn word(&mut self, s: &str) -> bool {
        if matches!(self.peek(), Tok::Word(x) if x == s) {
            self.next();
            true
        } else {
            false
        }
    }
    /// Requires and consumes symbol `s` (`&str`).
    ///
    /// Returns `Result<()>`; on mismatch reports the expected and actual tokens without
    /// advancing the cursor.
    fn expect(&mut self, s: &str) -> Result<()> {
        if self.sym(s) {
            Ok(())
        } else {
            Err(format!("expected `{s}`, got {}", self.peek()))
        }
    }
    /// Consumes a token and returns its identifier as `Result<String>`. Rejects non-word
    /// tokens, reserved language keywords and compiler-reserved `_nexa_` names. A failed parse
    /// may already have advanced the cursor.
    fn name(&mut self) -> Result<String> {
        match self.next() {
            Tok::Word(s)
                if !s.starts_with("_nexa_")
                    && ![
                        "fn",
                        "state",
                        "import",
                        "export",
                        "return",
                        "if",
                        "else",
                        "true",
                        "false",
                        "int",
                        "bool",
                        "string",
                        "computed",
                        "package",
                        "for",
                        "while",
                        "component",
                        "view",
                        "type",
                        "struct",
                        "map",
                        "some",
                        "none",
                        "async",
                        "await",
                        "on",
                        "timer",
                        "error",
                        "nil",
                        "defer",
                        "byte",
                        "float64",
                        "float8",
                        "float16",
                        "float32",
                        "float128",
                        "float256",
                        "float512",
                        "const",
                        "range",
                        "switch",
                        "case",
                        "default",
                        "interface",
                        "break",
                        "continue",
                        "store",
                        "persist",
                        "event",
                        "onevent",
                        "emit",
                        "specialize",
                        "enum",
                    ]
                    .contains(&s.as_str()) =>
            {
                Ok(s)
            }
            t => Err(format!("expected identifier, got {t}")),
        }
    }
    /// Parses an identifier with an optional single dotted qualifier.
    ///
    /// Returns `Result<String>` containing the joined name. Advances the cursor and propagates
    /// invalid identifier errors.
    fn qualified_name(&mut self) -> Result<String> {
        let mut n = self.name()?;
        if self.sym("::") {
            n.push('.');
            n.push_str(&self.name()?);
        }
        Ok(n)
    }
    /// Looks for a braced literal of a library generic, `alias::Name[types]{...}`,
    /// without consuming tokens. The alias has already been read. Returns `bool`.
    ///
    /// The parser does not know library types, and the same tokens can be an indexed name
    /// before a block. Braces count as a literal only if they start like a value and hold no
    /// statement end.
    fn library_generic_literal_ahead(&mut self) -> bool {
        let uppercase = matches!(self.t.get(self.p + 1), Some(Tok::Word(w))
            if w.as_bytes().first().is_some_and(u8::is_ascii_uppercase));
        if self.peek() != &Tok::Sym("::") || !uppercase {
            return false;
        }
        if self.t.get(self.p + 2) != Some(&Tok::Sym("[")) {
            return false;
        }
        let saved = self.p;
        self.p -= 1;
        let found = self.ty().is_ok() && self.sym("{") && self.literal_body_ahead();
        self.p = saved;
        found
    }
    /// The token behind the `[...]` group that opens at `at`. Looked at before a type
    /// is read on trial: reading every level of `a[a[a[0]]]` as a generic type would
    /// cost time quadratic in the depth.
    fn after_brackets(&self, at: usize) -> Option<&Tok> {
        let mut depth = 0usize;
        for (i, token) in self.t.iter().enumerate().skip(at) {
            match token {
                Tok::Sym("[") => depth += 1,
                Tok::Sym("]") => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return self.t.get(i + 1);
                    }
                }
                _ => {}
            }
        }
        None
    }
    /// Reports whether the tokens after `{` can only be literal values, not a block.
    fn literal_body_ahead(&self) -> bool {
        let starts_value = match self.peek() {
            Tok::Num(_) | Tok::MinInt | Tok::Float(_) | Tok::Str(_) | Tok::Text(_) => true,
            Tok::Sym(s) => matches!(*s, "-" | "!" | "("),
            Tok::Word(w) => !matches!(
                w.as_str(),
                "if" | "for" | "switch" | "onevent" | "case" | "default"
            ),
            _ => false,
        };
        if !starts_value {
            return false;
        }
        let mut depth = 0usize;
        for token in self.t.iter().skip(self.p) {
            match token {
                Tok::Sym("{") => depth += 1,
                Tok::Sym("}") if depth == 0 => return true,
                Tok::Sym("}") => depth -= 1,
                Tok::Sym(";") | Tok::Directive(_) | Tok::End => return false,
                _ => {}
            }
        }
        false
    }
    /// Parses type expressions with an explicit continuation stack, keeping the NXBC
    /// arity and length rules without a parser call-stack depth restriction.
    fn ty(&mut self) -> Result<Type> {
        self.ty_impl(false)
    }
    fn ty_impl(&mut self, assembly: bool) -> Result<Type> {
        enum Step {
            Parse,
            Postfix,
            Optional,
            Slice,
            Array(u64),
            MapKey,
            MapValue(Type),
            TupleFirst,
            TupleContinue(Vec<Type>),
            GenericContinue(String, Vec<Type>),
            CallableArgs(bool, Vec<Type>),
            CallableResult(bool, Vec<Type>),
        }
        let mut pending = vec![Step::Parse];
        let mut results = Vec::<Type>::new();
        while let Some(step) = pending.pop() {
            match step {
                Step::Parse => {
                    if !assembly {
                        pending.push(Step::Postfix);
                    }
                    if assembly
                        && (self.peek() == &Tok::Word("async".into())
                            || (self.peek() == &Tok::Word("callable".into())
                                && self.t.get(self.p + 1) == Some(&Tok::Sym("("))))
                    {
                        let asynchronous = self.word("async");
                        if !self.word("callable") {
                            return Err("expected callable type".into());
                        }
                        self.expect("(")?;
                        if self.sym(")") {
                            self.expect("-")?;
                            self.expect(">")?;
                            if self.word("void") {
                                results.push(Type::Reference(ReferenceType::Callable {
                                    asynchronous,
                                    signature: Arc::new(Signature {
                                        args: vec![],
                                        result: None,
                                    }),
                                }));
                            } else {
                                pending.push(Step::CallableResult(asynchronous, vec![]));
                                pending.push(Step::Parse);
                            }
                        } else {
                            pending.push(Step::CallableArgs(asynchronous, vec![]));
                            pending.push(Step::Parse);
                        }
                    } else if self.word("int") {
                        results.push(Type::Int);
                    } else if self.word("byte") {
                        results.push(Type::Byte);
                    } else if self.word("float64") {
                        results.push(Type::Float64);
                    } else if let Some(width) = match self.peek() {
                        Tok::Word(name) => FloatWidth::named(name),
                        _ => None,
                    } {
                        self.next();
                        results.push(Type::Float(width));
                    } else if self.word("bool") {
                        results.push(Type::Bool);
                    } else if self.word("string") {
                        results.push(Type::String);
                    } else if self.word("error") {
                        results.push(Type::Error);
                    } else if !assembly && self.word("HostSubscription") {
                        results.push(Type::Reference(ReferenceType::HostSubscription));
                    } else if !assembly && self.word("NsiSubscription") {
                        results.push(Type::Reference(ReferenceType::NsiSubscription));
                    } else if self.sym("(") {
                        pending.push(Step::TupleFirst);
                        pending.push(Step::Parse);
                    } else if self.sym("?") {
                        pending.push(Step::Optional);
                        pending.push(Step::Parse);
                    } else if assembly && self.sym("[") {
                        if self.sym("]") {
                            pending.push(Step::Slice);
                            pending.push(Step::Parse);
                        } else {
                            let Tok::Num(n) = self.next() else {
                                return Err("array length required".into());
                            };
                            if n < 0 {
                                return Err("array length limit".into());
                            }
                            self.expect("]")?;
                            pending.push(Step::Array(n as u64));
                            pending.push(Step::Parse);
                        }
                    } else if self.word("map") {
                        self.expect("[")?;
                        pending.push(Step::MapKey);
                        pending.push(Step::Parse);
                    } else {
                        let name = if assembly {
                            assembly::descriptor_name(self)?
                        } else {
                            self.qualified_name()?
                        };
                        if self.peek() == &Tok::Sym("[")
                            && (assembly
                                || !matches!(
                                    self.t.get(self.p + 1),
                                    Some(Tok::Num(_) | Tok::Sym("]"))
                                ))
                        {
                            self.expect("[")?;
                            pending.push(Step::GenericContinue(name, vec![]));
                            pending.push(Step::Parse);
                        } else {
                            results.push(Type::Struct(name, vec![].into()));
                        }
                    }
                }
                Step::Postfix => {
                    while self.sym("[") {
                        let ty = results.pop().ok_or("type stack")?;
                        if self.sym("]") {
                            #[cfg(feature = "without-slice")]
                            return Err("feature disabled by compiler profile: slice".into());
                            #[cfg(not(feature = "without-slice"))]
                            results.push(Type::Slice(Arc::new(ty)));
                        } else {
                            #[cfg(feature = "without-array")]
                            return Err("feature disabled by compiler profile: array".into());
                            #[cfg(not(feature = "without-array"))]
                            {
                                let Tok::Num(n) = self.next() else {
                                    return Err("array length required".into());
                                };
                                if n < 0 {
                                    return Err("array length limit".into());
                                }
                                self.expect("]")?;
                                results.push(Type::Array(n as u64, Arc::new(ty)));
                            }
                        }
                    }
                }
                #[cfg(feature = "without-optional")]
                Step::Optional => {
                    return Err("feature disabled by compiler profile: optional".into())
                }
                #[cfg(not(feature = "without-optional"))]
                Step::Optional => {
                    let ty = results.pop().ok_or("type stack")?;
                    results.push(Type::Optional(Arc::new(ty)));
                }
                #[cfg(feature = "without-slice")]
                Step::Slice => return Err("feature disabled by compiler profile: slice".into()),
                #[cfg(not(feature = "without-slice"))]
                Step::Slice => {
                    let ty = results.pop().ok_or("type stack")?;
                    results.push(Type::Slice(Arc::new(ty)));
                }
                #[cfg(feature = "without-array")]
                Step::Array(..) => return Err("feature disabled by compiler profile: array".into()),
                #[cfg(not(feature = "without-array"))]
                Step::Array(count) => {
                    let ty = results.pop().ok_or("type stack")?;
                    results.push(Type::Array(count, Arc::new(ty)));
                }
                #[cfg(feature = "without-map")]
                Step::MapKey => return Err("feature disabled by compiler profile: map".into()),
                #[cfg(not(feature = "without-map"))]
                Step::MapKey => {
                    let key = results.pop().ok_or("type stack")?;
                    self.expect(if assembly { "]" } else { "," })?;
                    pending.push(Step::MapValue(key));
                    pending.push(Step::Parse);
                }
                #[cfg(feature = "without-map")]
                Step::MapValue(..) => {
                    return Err("feature disabled by compiler profile: map".into())
                }
                #[cfg(not(feature = "without-map"))]
                Step::MapValue(key) => {
                    let value = results.pop().ok_or("type stack")?;
                    if !assembly {
                        self.expect("]")?;
                    }
                    results.push(Type::Map(Arc::new(key), Arc::new(value)));
                }
                #[cfg(feature = "without-tuple")]
                Step::TupleFirst => {
                    return Err("feature disabled by compiler profile: tuple".into())
                }
                #[cfg(not(feature = "without-tuple"))]
                Step::TupleFirst => {
                    let first = results.pop().ok_or("type stack")?;
                    self.expect(",")?;
                    pending.push(Step::TupleContinue(vec![first]));
                    pending.push(Step::Parse);
                }
                #[cfg(feature = "without-tuple")]
                Step::TupleContinue(..) => {
                    return Err("feature disabled by compiler profile: tuple".into())
                }
                #[cfg(not(feature = "without-tuple"))]
                Step::TupleContinue(mut items) => {
                    items.push(results.pop().ok_or("type stack")?);
                    if self.sym(")") {
                        results.push(Type::Tuple(items.into()));
                    } else {
                        self.expect(",")?;
                        pending.push(Step::TupleContinue(items));
                        pending.push(Step::Parse);
                    }
                }
                Step::CallableArgs(asynchronous, mut args) => {
                    args.push(results.pop().ok_or("callable type stack")?);
                    if self.sym(",") {
                        pending.push(Step::CallableArgs(asynchronous, args));
                        pending.push(Step::Parse);
                    } else {
                        self.expect(")")?;
                        self.expect("-")?;
                        self.expect(">")?;
                        if self.word("void") {
                            results.push(Type::Reference(ReferenceType::Callable {
                                asynchronous,
                                signature: Arc::new(Signature { args, result: None }),
                            }));
                        } else {
                            pending.push(Step::CallableResult(asynchronous, args));
                            pending.push(Step::Parse);
                        }
                    }
                }
                Step::CallableResult(asynchronous, args) => {
                    let result = results.pop().ok_or("callable result type stack")?;
                    results.push(Type::Reference(ReferenceType::Callable {
                        asynchronous,
                        signature: Arc::new(Signature {
                            args,
                            result: Some(result),
                        }),
                    }));
                }
                Step::GenericContinue(name, mut args) => {
                    args.push(results.pop().ok_or("type stack")?);
                    if self.sym(",") {
                        pending.push(Step::GenericContinue(name, args));
                        pending.push(Step::Parse);
                    } else {
                        self.expect("]")?;
                        self.require_feature("generics")?;
                        results.push(type_exports::application(name, args));
                    }
                }
            }
        }
        if results.len() != 1 {
            return Err("invalid type expression".into());
        }
        let ty = results.pop().ok_or("invalid type expression")?;
        features::require_profile_type(&self.disabled_features, &ty)?;
        Ok(ty)
    }
    /// Parses one import entry, shared by single declarations and grouped imports.
    fn import_entry(&mut self, a: &mut Ast) -> Result<()> {
        let explicit = if matches!(self.peek(), Tok::Word(_)) {
            Some(self.name()?)
        } else {
            None
        };
        let s = match self.next() {
            Tok::Str(s) if valid_import_path(&s) => s,
            _ => return Err("expected import path string".into()),
        };
        let alias = explicit.unwrap_or_else(|| s.rsplit('/').next().unwrap_or("").to_owned());
        if alias == "_" || a.imports.iter().any(|(n, p)| p == &s && n != &alias) {
            return Err("invalid or duplicate import path alias".into());
        }
        if let Some(old) = a.imports.insert(alias, s.clone()) {
            if old != s {
                return Err("conflicting import alias".into());
            }
        }
        Ok(())
    }
    fn use_entry(&mut self, a: &mut Ast) -> Result<()> {
        let first = self.name()?;
        let mut path = first.clone();
        let explicit_path = matches!(self.peek(), Tok::Str(_));
        let alias = if explicit_path {
            let Tok::Str(value) = self.next() else {
                unreachable!()
            };
            path = value;
            first
        } else {
            while self.sym("::") {
                path.push('/');
                path.push_str(&self.name()?);
            }
            path.rsplit('/').next().unwrap_or("").to_owned()
        };
        if !explicit_path && !path.contains('/') && stdlib::has_package(&format!("std/{path}")) {
            path = format!("std/{path}");
        }
        if alias == "_"
            || path.split('/').next() == Some("core")
            || !valid_import_path(&path)
            || a.imports.iter().any(|(n, p)| p == &path && n != &alias)
        {
            return Err("invalid or duplicate use path alias".into());
        }
        if let Some(old) = a.imports.insert(alias, path.clone()) {
            if old != path {
                return Err("conflicting use alias".into());
            }
        }
        Ok(())
    }
    // IDs in registry declarations are identity numbers, never guest function IDs.
    fn nsi_identity(&mut self) -> Result<Id> {
        let Tok::Num(value) = self.next() else {
            return Err("expected NSI identity".into());
        };
        if value == 0 {
            if let Tok::Word(word) = self.peek() {
                if let Some(hex) = word.strip_prefix('x') {
                    if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err("invalid hexadecimal NSI identity".into());
                    }
                    let id = Id::new(
                        u128::from_str_radix(hex, 16).map_err(|_| "NSI identity overflow")?,
                    )?;
                    self.next();
                    return Ok(id);
                }
            }
        }
        Id::new(u128::try_from(value).map_err(|_| "invalid NSI identity")?)
    }

    /** A host declaration inside `#registry`: something this program requires from the
    application that runs it. `component name(type property, ...) { event e(types);
    slot s; }`, `function path::name(types) -> type` or `event path::name(types)`. **/
    fn host_declaration(&mut self, a: &mut Ast, assembly: bool) -> Result<()> {
        if self.word("component") {
            let name = self.name()?;
            let mut component = contracts::Component::named(&name);
            for (property, ty) in self.params()? {
                component = component.property(&property, ty);
            }
            self.expect("{")?;
            while !self.sym("}") {
                if self.word("event") {
                    let event = self.name()?;
                    let args = self.host_types(assembly)?;
                    component = component.event(&event, &args);
                } else if self.word("slot") {
                    component = component.slot(&self.name()?);
                } else {
                    return Err("expected event or slot in a host component".into());
                }
                self.expect(";")?;
            }
            a.host_components.push(component);
            return Ok(());
        }
        let event = self.word("event");
        if !event && !self.word("function") {
            return Err("expected component, function, event or an NSI identity".into());
        }
        let mut path = vec![self.name()?];
        while self.sym("::") {
            path.push(self.name()?);
        }
        let name = path.pop().unwrap_or_default();
        if path.is_empty() {
            return Err("host declarations need a path, as in demo::name".into());
        }
        let alias = path.join("/");
        let args = self.host_types(assembly)?;
        if event {
            a.host_events.push(contracts::HostEvent {
                id: contracts::event_id(&alias, &name),
                alias,
                name,
                args,
            });
            return Ok(());
        }
        self.expect("-")?;
        self.expect(">")?;
        let result = if self.word("void") {
            None
        } else {
            Some(self.ty_impl(assembly)?)
        };
        a.host_functions.push(HostFunction {
            id: contracts::function_id(&alias, &name),
            alias,
            name,
            signature: Signature { args, result },
        });
        Ok(())
    }

    /** A parenthesised type list; a parameter name after a type is allowed. **/
    fn host_types(&mut self, assembly: bool) -> Result<Vec<Type>> {
        self.expect("(")?;
        let mut types = vec![];
        if !self.sym(")") {
            loop {
                types.push(self.ty_impl(assembly)?);
                if matches!(self.peek(), Tok::Word(_)) {
                    self.next();
                }
                if self.sym(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        Ok(types)
    }

    fn nsi_registry(&mut self, a: &mut Ast, assembly: bool) -> Result<()> {
        self.expect("{")?;
        while !self.sym("}") {
            if matches!(self.peek(), Tok::Word(_)) {
                self.host_declaration(a, assembly)?;
                self.sym(";");
                continue;
            }
            let manufacturer = self.nsi_identity()?;
            self.expect(":")?;
            let namespace = self.nsi_identity()?;
            let event = self.word("event");
            let asynchronous = !event && self.word("async");
            let name = self.name()?;
            self.expect("@")?;
            let Tok::Str(version) = self.next() else {
                return Err("expected NSI symbol version".into());
            };
            let (major, minor) = version.split_once('.').ok_or("invalid NSI version")?;
            let symbol = NsiSymbol {
                manufacturer,
                namespace,
                name,
                version: SymbolVersion {
                    major: major.parse().map_err(|_| "NSI major version overflow")?,
                    minor: minor.parse().map_err(|_| "NSI minor version overflow")?,
                },
            };
            self.expect("(")?;
            let mut args = Vec::new();
            if !self.sym(")") {
                loop {
                    args.push(self.ty_impl(assembly)?);
                    if self.sym(")") {
                        break;
                    }
                    self.expect(",")?;
                }
            }
            let result = if event {
                None
            } else {
                self.expect("-")?;
                self.expect(">")?;
                if self.word("void") {
                    None
                } else {
                    Some(self.ty_impl(assembly)?)
                }
            };
            self.expect("=")?;
            let alias = self.name()?;
            if reserved(&alias)
                || a.nsi_functions.contains_key(&alias)
                || a.nsi_events.contains_key(&alias)
            {
                return Err("duplicate or reserved NSI source alias".into());
            }
            if event {
                a.nsi_events.insert(alias, NsiEvent { symbol, args });
            } else {
                a.nsi_functions.insert(
                    alias,
                    NsiFunction {
                        symbol,
                        signature: Signature { args, result },
                        asynchronous,
                    },
                );
            }
            self.sym(";");
        }
        Ok(())
    }

    /** One `#dynlib` declaration: `Name@1.0 (types) -> type = ALIAS`. Without `@1.0`
    the library's default version of the function is meant. **/
    fn dynlib_entry(text: &str, a: &mut Ast, disabled: &[String]) -> Result<()> {
        features::require_compiler_feature(disabled, "dynlibs")?;
        let mut p = Parser {
            t: lex(text)?,
            p: 0,
            instance_handlers: vec![],
            instance_handler_prefix: 0,
            disabled_features: disabled.to_vec(),
            source: 0,
            lines: vec![],
        };
        let name = p.name()?;
        let version = if p.sym("@") {
            let Tok::Str(version) = p.next() else {
                return Err("expected a version such as @1.0 in #dynlib".into());
            };
            let (major, minor) = version
                .split_once('.')
                .ok_or("invalid version in #dynlib")?;
            Some(SymbolVersion {
                major: major.parse().map_err(|_| "invalid version in #dynlib")?,
                minor: minor.parse().map_err(|_| "invalid version in #dynlib")?,
            })
        } else {
            None
        };
        p.expect("(")?;
        let mut args = Vec::new();
        if !p.sym(")") {
            loop {
                args.push(p.ty_impl(false)?);
                if p.sym(")") {
                    break;
                }
                p.expect(",")?;
            }
        }
        p.expect("-")?;
        p.expect(">")?;
        let result = if p.word("void") {
            None
        } else {
            Some(p.ty_impl(false)?)
        };
        p.expect("=")?;
        let alias = p.name()?;
        p.sym(";");
        if p.peek() != &Tok::End {
            return Err("trailing #dynlib declaration".into());
        }
        if reserved(&alias)
            || a.dynlib_functions.contains_key(&alias)
            || a.nsi_functions.contains_key(&alias)
            || a.nsi_events.contains_key(&alias)
        {
            return Err(format!("duplicate or reserved #dynlib alias {alias}"));
        }
        a.dynlib_functions.insert(
            alias,
            DynFunction {
                name,
                version,
                signature: Signature { args, result },
            },
        );
        Ok(())
    }

    fn registry_entry(text: &str, a: &mut Ast, disabled: &[String]) -> Result<()> {
        let mut p = Parser {
            t: lex(&format!("{{ {text} }}"))?,
            p: 0,
            instance_handlers: vec![],
            instance_handler_prefix: 0,
            disabled_features: disabled.to_vec(),
            source: 0,
            lines: vec![],
        };
        p.nsi_registry(a, false)?;
        if p.peek() != &Tok::End {
            return Err("trailing registry declaration".into());
        }
        Ok(())
    }

    /// Parses top-level declarations into `a` (`&mut Ast`).
    ///
    /// Returns `Result<()>`; validates declaration syntax, import aliases, duplicate type
    /// definitions and declaration limits. Advances the cursor and adds declarations
    /// incrementally; errors do not roll back earlier additions.
    /// Parses a nominal enum using the existing integer representations.
    fn enum_decl(&mut self) -> Result<(String, Type)> {
        if cfg!(feature = "without-enum") {
            return Err("feature disabled by compiler profile: enum".into());
        }
        self.require_feature("enum")?;
        let name = self.name()?;
        let base = if self.sym(":") {
            if self.word("byte") || self.word("uint8") {
                EnumBase::Byte
            } else if self.word("int") || self.word("int64") {
                EnumBase::Int
            } else {
                return Err("enum base must be int or byte".into());
            }
        } else {
            EnumBase::Int
        };
        let base_feature = if base == EnumBase::Byte {
            "byte"
        } else {
            "int"
        };
        if features::BUILD_DISABLED_CAPABILITIES.contains(&base_feature) {
            return Err(format!(
                "feature disabled by compiler profile: {base_feature}"
            ));
        }
        self.require_feature(base_feature)?;
        self.expect("{")?;
        let mut members = Vec::<(String, i64)>::new();
        while !self.sym("}") {
            let member = self.name()?;
            let number = if self.sym("=") {
                let negative = self.sym("-");
                match self.next() {
                    Tok::Num(n) if negative => n.checked_neg().ok_or("enum value overflow")?,
                    Tok::Num(n) => n,
                    Tok::MinInt if negative => i64::MIN,
                    Tok::MinInt => return Err("integer out of range".into()),
                    _ => return Err("enum member requires an integer literal".into()),
                }
            } else if let Some((_, previous)) = members.last() {
                previous.checked_add(1).ok_or("enum value overflow")?
            } else {
                0
            };
            members.push((member, number));
            if self.sym("}") {
                break;
            }
            self.expect(",")?;
        }
        let ty = Type::Enum(name.clone(), base, members.into());
        ty.validate()?;
        Ok((name, ty))
    }

    fn parse(&mut self, a: &mut Ast) -> Result<()> {
        self.instance_handler_prefix = a.functions.len();
        while self.peek() != &Tok::End {
            if let Tok::Directive(text) = self.peek().clone() {
                self.next();
                if let Some(entry) = text.strip_prefix("dynlibl ") {
                    Self::dynlib_entry(entry, a, &self.disabled_features)?;
                    continue;
                }
                let entry = text
                    .strip_prefix("registryl ")
                    .ok_or("only registry and dynlib declarations are valid at module scope")?;
                Self::registry_entry(entry, a, &self.disabled_features)?;
                continue;
            }
            if matches!(self.peek(), Tok::Sym("[")) {
                self.export_attributes(a)?;
                continue;
            }
            if self.sym("@") {
                if !self.word("use") {
                    return Err("expected @use".into());
                }
                if self.sym("(") {
                    while !self.sym(")") {
                        self.use_entry(a)?;
                        if self.sym(")") {
                            break;
                        }
                        self.expect(",")?;
                    }
                } else {
                    self.use_entry(a)?;
                }
                continue;
            }
            if self.word("const") {
                let at = self.here();
                let c = self.constant()?;
                self.expect(";")?;
                a.declared_at.insert(c.0.clone(), at);
                a.constants.push(c);
                continue;
            }
            let storage = if self.word("state") {
                Some(Storage::State)
            } else if self.word("store") {
                Some(Storage::Store)
            } else if self.word("persist") {
                Some(Storage::Persist)
            } else {
                None
            };
            if let Some(storage) = storage {
                let mut s = self.state()?;
                s.storage = storage;
                a.states.push(s);
                continue;
            }
            let exported = self.word("export");
            if exported && self.word("specialize") {
                self.require_feature("generics")?;
                let name = self.name()?;
                self.expect("[")?;
                let mut types = vec![self.ty()?];
                while self.sym(",") {
                    types.push(self.ty()?);
                }
                self.expect("]")?;
                self.expect(";")?;
                a.specializations.push((name, types));
                continue;
            }
            let virtual_component = self.word("virtual");
            if virtual_component || self.word("component") {
                if virtual_component && !self.word("component") {
                    return Err("expected component after virtual".into());
                }
                self.require_feature("components")?;
                let mut c = self.component(virtual_component)?;
                c.exported = exported;
                a.components.push(c);
                continue;
            }
            if self.word("enum") {
                let (name, ty) = self.enum_decl()?;
                if reserved(&name)
                    || a.interfaces.contains_key(&name)
                    || a.types.insert(name.clone(), ty).is_some()
                {
                    return Err("duplicate or reserved enum type".into());
                }
                if exported && !a.public_types.insert(name) {
                    return Err("duplicate public type".into());
                }
                continue;
            }
            let declared = self.here();
            let interface = self.word("interface");
            if interface || self.word("struct") {
                self.require_feature(if interface { "interfaces" } else { "struct" })?;
                let name = self.name()?;
                if exported && !a.public_types.insert(name.clone()) {
                    return Err("duplicate public type".into());
                }
                let mut generic = vec![];
                if self.sym("[") {
                    self.require_feature("generics")?;
                    loop {
                        let n = self.name()?;
                        let constraint = if matches!(self.peek(), Tok::Sym("," | "]")) {
                            "any".into()
                        } else {
                            self.qualified_name()?
                        };
                        if generic.iter().any(|(x, _)| x == &n) {
                            return Err("duplicate generic type parameter".into());
                        }
                        generic.push((n, constraint));
                        if self.sym("]") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                if interface {
                    #[cfg(feature = "without-interfaces")]
                    return Err("feature disabled by compiler profile: interfaces".into());
                    #[cfg(not(feature = "without-interfaces"))]
                    {
                        if !generic.is_empty() {
                            return Err("generic interfaces are not yet supported".into());
                        }
                        self.expect("{")?;
                        let mut methods: Vec<(String, Vec<Type>, Option<Type>)> = vec![];
                        while !self.sym("}") {
                            let n = self.name()?;
                            let args = self.params()?.into_iter().map(|(_, t)| t).collect();
                            let result = if matches!(self.peek(), Tok::Sym(";" | "}")) {
                                None
                            } else {
                                Some(self.ty()?)
                            };
                            if methods.iter().any(|(m, _, _)| m == &n) {
                                return Err("duplicate interface method or limit".into());
                            }
                            methods.push((n, args, result));
                            self.expect(";")?;
                        }
                        if a.interfaces.insert(name, methods).is_some() {
                            return Err("duplicate interface".into());
                        }
                        continue;
                    }
                }
                #[cfg(feature = "without-struct")]
                return Err("feature disabled by compiler profile: struct".into());
                #[cfg(not(feature = "without-struct"))]
                {
                    self.expect("{")?;
                    let mut f = vec![];
                    let mut events = Vec::<nexa::execution::StructEvent>::new();
                    let mut event_names = BTreeSet::new();
                    while !self.sym("}") {
                        let public_event = self.word("export");
                        if self.word("event") {
                            self.require_feature("events.struct")?;
                            let name = self.name()?;
                            let params = self.params()?;
                            let mut names = BTreeSet::new();
                            if params.iter().any(|(name, _)| !names.insert(name)) {
                                return Err("duplicate struct event parameter".into());
                            }
                            if !event_names.insert(name.clone()) {
                                return Err("duplicate struct event or count limit".into());
                            }
                            self.expect(";")?;
                            events.push(nexa::execution::StructEvent {
                                name,
                                exported: public_event,
                                args: params.into_iter().map(|(_, ty)| ty).collect(),
                            });
                            continue;
                        }
                        if public_event
                            || matches!(self.peek(), Tok::Word(w) if w == "onevent" || w == "async")
                        {
                            return Err("only event declarations without handlers are allowed inside a struct".into());
                        }
                        let t = self.ty()?;
                        let n = self.name()?;
                        f.push((n, t));
                        self.expect(";")?;
                    }
                    if f.iter().any(|(field, _)| event_names.contains(field)) {
                        return Err("struct event conflicts with a data field".into());
                    }
                    if !events.is_empty() {
                        if !generic.is_empty() {
                            a.generic_struct_event_params
                                .insert(name.clone(), generic.clone());
                        }
                        a.struct_events.insert(name.clone(), events);
                    }
                    a.declared_at.insert(name.clone(), declared);
                    if a.types
                        .insert(
                            name.clone(),
                            if generic.is_empty() {
                                Type::Struct(name, f.into())
                            } else {
                                type_exports::template(name, generic, f)
                            },
                        )
                        .is_some()
                    {
                        return Err("duplicate struct".into());
                    }
                    continue;
                }
            }
            let asynchronous = self.word("async");
            if asynchronous {
                self.require_feature("async")?;
            }
            let handler = self.word("onevent");
            if handler || self.word("event") {
                #[cfg(feature = "without-events")]
                return Err("feature disabled by compiler profile: events".into());
                #[cfg(not(feature = "without-events"))]
                {
                    self.require_feature("events")?;
                    if asynchronous && !handler {
                        return Err("async requires an event handler".into());
                    }
                    let name = if handler {
                        self.qualified_name()?
                    } else {
                        self.name()?
                    };
                    if exported && name.contains('.') {
                        return Err("cannot export an imported event".into());
                    }
                    let params = self.params()?;
                    let mut names = BTreeSet::new();
                    if params.iter().any(|(name, _)| !names.insert(name)) {
                        return Err("duplicate module event parameter".into());
                    }
                    let args = params.iter().map(|(_, ty)| ty.clone()).collect();
                    let handler = if handler {
                        let internal = format!("_nexa_event_handler_{}", a.module_events.len());
                        let at = self.here();
                        let body = self.block()?;
                        a.functions.push(Decl {
                            at,
                            name: internal.clone(),
                            method: None,
                            generic: vec![],
                            exported: false,
                            asynchronous,
                            params,
                            result: None,
                            body,
                        });
                        Some(internal)
                    } else {
                        self.expect(";")?;
                        None
                    };
                    a.module_events.push(ModuleEventDecl {
                        name,
                        args,
                        handler,
                        exported,
                    });
                    continue;
                }
            }
            if !self.word("fn") {
                return Err(format!("expected declaration, got {}", self.next()));
            }
            a.functions.push(self.function(exported, asynchronous)?);
        }
        a.functions.append(&mut self.instance_handlers);
        Ok(())
    }
    /// Parses a constant declaration after its keyword.
    ///
    /// Returns `Result<(String, Option<Type>, Expr)>` containing its name, optional explicit
    /// type and initializer expression. Advances the cursor, accepting an optional semicolon;
    /// propagates syntax errors.
    fn constant(&mut self) -> Result<(String, Option<Type>, Expr)> {
        let t = self.ty()?;
        let n = self.name()?;
        self.expect("=")?;
        let e = self.expr(0)?;
        Ok((n, Some(t), e))
    }
    /// Parses a named, typed state initializer into `Result<StateDecl>`. Advances the cursor
    /// and accepts an optional semicolon. The default storage class is `Storage::State`; the
    /// caller may replace it. Rejects invalid names, types or initializer syntax.
    fn state(&mut self) -> Result<StateDecl> {
        let at = self.here();
        let ty = self.ty()?;
        let name = self.name()?;
        self.expect("=")?;
        let initial = self.expr(0)?;
        self.expect(";")?;
        Ok(StateDecl {
            at,
            name,
            ty,
            initial,
            storage: Storage::State,
        })
    }
    /// Parses a parenthesized parameter list into `Result<Vec<(String, Type)>>` in declaration
    /// order. Advances the cursor; rejects malformed parameter syntax and excessive parameter
    /// counts.
    fn params(&mut self) -> Result<Vec<(String, Type)>> {
        self.expect("(")?;
        let mut params = vec![];
        if !self.sym(")") {
            loop {
                let t = self.ty()?;
                let n = self.name()?;
                params.push((n, t));
                if self.sym(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        Ok(params)
    }
    /// Parses a function or receiver method after the `fn` keyword. `exported` (`bool`) and
    /// `asynchronous` (`bool`) carry modifiers already consumed by the caller.
    ///
    /// Returns `Result<Decl>` with its internal name, optional method name, generic parameters,
    /// parameters, result and body. Inserts a receiver as the first parameter. Advances the
    /// cursor; rejects invalid declarations, independent method type parameters and duplicate
    /// or excessive generic parameters.
    /** Reads the `[version ...]` and `[variants ...]` lines above an exported declaration.
     * Each stands on its own line, directly above the next line or the declaration. **/
    fn export_attributes(&mut self, a: &mut Ast) -> Result<()> {
        let at = self.here();
        let mut version = None;
        let mut variants = None;
        while matches!(self.peek(), Tok::Sym("[")) {
            let line = self.here().line;
            self.next();
            if self.word("version") {
                if version.is_some() {
                    return Err("only one [version] line per declaration".into());
                }
                let (name, text) = match self.next() {
                    Tok::Float(text) => (None, text),
                    Tok::Word(name) => {
                        self.expect("@")?;
                        let Tok::Str(text) = self.next() else {
                            return Err("expected [version Name@major.minor]".into());
                        };
                        if !valid_name(&name) || name.starts_with("_nexa_") {
                            return Err(format!("invalid public name in [version]: {name}"));
                        }
                        (Some(name), text)
                    }
                    _ => {
                        return Err(
                            "expected [version major.minor] or [version Name@major.minor]".into(),
                        )
                    }
                };
                let parsed = symbol_version(&text)
                    .ok_or_else(|| format!("invalid version in [version]: {text}"))?;
                let default = self.word("default");
                version = Some((name, parsed, default));
            } else if self.word("variants") {
                if variants.is_some() {
                    return Err("only one [variants] line per declaration".into());
                }
                let mut names = vec![];
                while let Tok::Word(_) = self.peek() {
                    let name = self.name()?;
                    if names.contains(&name) {
                        return Err(format!("{name} appears twice in [variants]"));
                    }
                    names.push(name);
                }
                variants = Some(names);
            } else {
                return Err(format!(
                    "expected [version ...] or [variants ...], got {}",
                    self.peek()
                ));
            }
            self.expect("]")?;
            if self.peek() != &Tok::End
                && self.here().line != line + 1
                && self.lines.get(self.p).is_some()
            {
                return Err(
                    "a [version] or [variants] line stands directly above its declaration".into(),
                );
            }
        }
        let mut p = self.p;
        let word = |p: usize| match self.t.get(p) {
            Some(Tok::Word(w)) => Some(w.as_str()),
            _ => None,
        };
        if word(p) != Some("export") {
            return Err("[version] and [variants] belong above an exported declaration".into());
        }
        p += 1;
        if matches!(word(p), Some("async" | "virtual")) {
            p += 1;
        }
        let kind = match word(p) {
            Some("fn") => ExportKind::Function,
            Some("struct" | "enum") => ExportKind::Type,
            Some("interface") => ExportKind::Interface,
            Some("component") => ExportKind::Component,
            _ => {
                return Err(
                    "[version] and [variants] are for exported fn, struct, enum, interface and component declarations".into(),
                )
            }
        };
        let target = word(p + 1)
            .ok_or("expected the name of the declaration")?
            .to_owned();
        if matches!(self.t.get(p + 2), Some(Tok::Sym("::"))) {
            return Err("[version] is not available for methods".into());
        }
        if variants.is_some() && kind != ExportKind::Interface {
            return Err("[variants] belongs above an exported interface".into());
        }
        a.export_attributes.push(ExportAttribute {
            kind,
            target,
            at,
            version,
            variants,
        });
        Ok(())
    }
    fn function(&mut self, exported: bool, asynchronous: bool) -> Result<Decl> {
        let at = self.here();
        if asynchronous {
            self.require_feature("async")?;
        }
        let first = self.name()?;
        let mut receiver = None;
        let mut raw = first.clone();
        let mut generic = vec![];
        if self.sym("::") {
            receiver = Some(Type::Struct(first.clone(), vec![].into()));
            raw = self.name()?;
        }
        if self.sym("[") {
            self.require_feature("generics")?;
            if receiver.is_some() {
                return Err("independent generic method parameters are not supported".into());
            }
            loop {
                let n = self.name()?;
                let constraint = if matches!(self.peek(), Tok::Sym("," | "]")) {
                    "any".into()
                } else {
                    self.qualified_name()?
                };
                if generic.iter().any(|(x, _)| x == &n) {
                    return Err("duplicate generic parameter".into());
                }
                generic.push((n, constraint));
                if self.sym("]") {
                    break;
                }
                self.expect(",")?;
            }
        }
        if !generic.is_empty() && self.sym("::") {
            receiver = Some(type_exports::application(
                first.clone(),
                generic
                    .iter()
                    .map(|(n, _)| Type::Struct(n.clone(), vec![].into()))
                    .collect(),
            ));
            raw = self.name()?;
        }
        if receiver.is_some() {
            self.require_feature("methods")?;
        }
        let method = receiver.as_ref().map(|_| raw.clone());
        let name = if receiver.is_some() {
            method_name(&first, &raw)
        } else {
            raw
        };
        let params = if let Some(t) = receiver {
            self.expect("(")?;
            if !self.word("self") {
                return Err("method requires self receiver".into());
            }
            let mut params = vec![("self".to_owned(), t)];
            if !self.sym(")") {
                self.expect(",")?;
                loop {
                    let ty = self.ty()?;
                    params.push((self.name()?, ty));
                    if self.sym(")") {
                        break;
                    }
                    self.expect(",")?;
                }
            }
            params
        } else {
            self.params()?
        };
        let result = if matches!(self.peek(), Tok::Sym("{")) {
            None
        } else {
            Some(self.ty()?)
        };
        let handler_start = self.instance_handlers.len();
        let body = self.block()?;
        // Instance handlers are lowered to private functions. Inside a generic
        // declaration they must inherit its type parameters, not unresolved T.
        if !generic.is_empty() {
            for handler in &mut self.instance_handlers[handler_start..] {
                handler.generic = generic.clone();
            }
        }
        Ok(Decl {
            at,
            name,
            method,
            generic,
            exported,
            asynchronous,
            params,
            result,
            body,
        })
    }
    /// Parses a component declaration into `Result<ComponentAst>` with props, state, events,
    /// slots, computed expressions, timers, lifecycle hooks, functions and a view. Advances the
    /// cursor and synthesizes internal callback declarations for timers and hooks. Rejects
    /// malformed or duplicate members, unsupported lifecycle phases, missing or repeated views
    /// and resource-limit violations.
    #[cfg(any(feature = "without-components", feature = "without-nxsharp"))]
    fn component(&mut self, _virtual_component: bool) -> Result<ComponentAst> {
        Err("feature disabled by compiler profile: components".into())
    }
    #[cfg(not(any(feature = "without-components", feature = "without-nxsharp")))]
    fn component(&mut self, virtual_component: bool) -> Result<ComponentAst> {
        let name = self.name()?;
        let props = self.params()?;
        let mut a = ComponentAst {
            virtual_component,
            name,
            props,
            ..Default::default()
        };
        self.expect("{")?;
        while !self.sym("}") {
            if self.word("state") {
                a.states.push(self.state()?);
            } else if self.word("event") {
                self.require_feature("events")?;
                let name = self.name()?;
                self.expect("(")?;
                let mut args = vec![];
                if !self.sym(")") {
                    loop {
                        args.push(self.ty()?);
                        self.name()?;
                        if self.sym(")") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                a.events.push((name, args));
                self.expect(";")?;
            } else if self.word("slot") {
                a.slots.push(self.name()?);
                self.expect(";")?;
            } else if self.word("computed") {
                let n = self.name()?;
                self.expect("=")?;
                let e = self.expr(0)?;
                if a.computed.insert(n, e).is_some() {
                    return Err("duplicate computed or limit".into());
                }
                self.expect(";")?;
            } else if self.word("timer") {
                let repeat = if self.word("after") {
                    false
                } else if self.word("every") {
                    true
                } else {
                    return Err("timer requires after or every".into());
                };
                let Tok::Num(ms) = self.next() else {
                    return Err("timer requires literal milliseconds".into());
                };
                if ms <= 0 || ms > i64::from(ui::MAX_TIMER_MS) {
                    return Err("timer interval or count limit".into());
                }
                let name = format!("_nexa_timer_{}", a.timers.len());
                let at = self.here();
                let body = self.block()?;
                a.timers.push((name.clone(), ms as u32, repeat));
                a.functions.push(Decl {
                    at,
                    name,
                    method: None,
                    generic: vec![],
                    exported: false,
                    asynchronous: true,
                    params: vec![],
                    result: None,
                    body,
                });
            } else if self.word("on") {
                let phase = self.name()?;
                if !["mount", "unmount", "suspend", "resume", "privacy"].contains(&phase.as_str()) {
                    return Err("unknown lifecycle phase".into());
                }
                let name = format!("_nexa_hook_{phase}");
                let at = self.here();
                let body = self.block()?;
                a.functions.push(Decl {
                    at,
                    name,
                    method: None,
                    generic: vec![],
                    exported: false,
                    asynchronous: false,
                    params: vec![],
                    result: None,
                    body,
                });
            } else if self.word("async") {
                let event = self.word("onevent");
                if event {
                    self.require_feature("events")?;
                }
                if !event && !self.word("fn") {
                    return Err("expected async fn or onevent".into());
                }
                let handler = self.function(false, true)?;
                if event
                    && (handler.result.is_some()
                        || !handler.generic.is_empty()
                        || handler.method.is_some())
                {
                    return Err("invalid component event handler".into());
                }
                a.functions.push(handler);
            } else if matches!(self.peek(), Tok::Word(w) if w == "fn" || w == "onevent") {
                let event = self.word("onevent");
                if event {
                    self.require_feature("events")?;
                }
                if !event {
                    self.word("fn");
                }
                let handler = self.function(false, false)?;
                if event
                    && (handler.result.is_some()
                        || !handler.generic.is_empty()
                        || handler.method.is_some())
                {
                    return Err("invalid component event handler".into());
                }
                a.functions.push(handler);
            } else if self.word("viewnxdart") {
                if virtual_component {
                    return Err("virtual component cannot declare a view".into());
                }
                self.require_feature("viewnxdart")?;
                a.source_view_feature = features::SOURCE_VIEWNXDART;
                if a.view.is_some() {
                    return Err("duplicate view".into());
                }
                self.expect("{")?;
                let mut node = self.dart_node()?;
                self.expect(";")?;
                self.expect("}")?;
                normalize_ui(&mut node)?;
                a.view = Some(node);
            } else if self.word("viewnml") {
                if virtual_component {
                    return Err("virtual component cannot declare a view".into());
                }
                self.require_feature("viewnml")?;
                a.source_view_feature = features::SOURCE_VIEWNML;
                if a.view.is_some() {
                    return Err("duplicate view".into());
                }
                self.expect("{")?;
                let mut node = self.ui_node()?;
                normalize_ui(&mut node)?;
                a.view = Some(node);
                self.expect("}")?;
            } else {
                return Err(format!("invalid component member {}", self.next()));
            }
        }
        if a.view.is_none() && !virtual_component {
            return Err("component requires view".into());
        }
        if virtual_component && !a.slots.is_empty() {
            return Err("virtual component cannot declare view slots".into());
        }
        Ok(a)
    }
    /// Consumes a UI tag or member name and returns `Result<String>`. Rejects tokens that are
    /// not words accepted by `valid_name`; a failed match may already have consumed a token.
    fn tag_name(&mut self) -> Result<String> {
        match self.next() {
            Tok::Word(s) if valid_name(&s) => Ok(s),
            _ => Err("expected tag/member name".into()),
        }
    }
    /// Parses a UI component name, optionally qualified by one dot.
    ///
    /// Returns `Result<String>`; advances the cursor and propagates invalid tag-name errors.
    fn component_name(&mut self) -> Result<String> {
        let mut n = self.tag_name()?;
        if self.sym("::") {
            n.push('.');
            n.push_str(&self.tag_name()?);
        }
        Ok(n)
    }
    fn empty_ui_node(component: String) -> Result<UiNode> {
        if component.starts_with("_nexa_") {
            return Err("reserved UI name".into());
        }
        Ok(UiNode {
            at: At::default(),
            component,
            sensitive: false,
            slot: None,
            properties: vec![],
            events: vec![],
            conditions: vec![],
            twoway: vec![],
            children: vec![],
        })
    }
    fn quoted_ui_value(value: &str) -> Result<Expr> {
        if let Some(inner) = value.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            let mut parser = Parser {
                t: lex(inner)?,
                p: 0,
                instance_handlers: vec![],
                instance_handler_prefix: 0,
                disabled_features: vec![],
                source: 0,
                lines: vec![],
            };
            let expr = parser.expr(0)?;
            if parser.peek() != &Tok::End {
                return Err("trailing UI binding expression".into());
            }
            Ok(expr)
        } else {
            Ok(Expr::Val(Value::text(value)?))
        }
    }
    fn quoted_ui_property(key: &str, value: &str) -> Result<Expr> {
        let expr = Self::quoted_ui_value(value)?;
        if key == "text" && value.starts_with('{') && value.ends_with('}') {
            Ok(Expr::Text(vec![expr]))
        } else {
            Ok(expr)
        }
    }
    fn ui_handler_expr(expr: Expr) -> Result<(String, Option<Vec<Expr>>)> {
        match expr {
            Expr::Name(name) => Ok((name, None)),
            Expr::Call(None, name, args) => Ok((name, Some(args))),
            _ => Err("event binding requires a local handler name or call".into()),
        }
    }
    fn camel_suffix(key: &str, prefix: &str) -> Option<String> {
        let suffix = key.strip_prefix(prefix)?;
        let first = suffix.chars().next()?;
        if !first.is_ascii_uppercase() {
            return None;
        }
        Some(format!(
            "{}{}",
            first.to_ascii_lowercase(),
            &suffix[first.len_utf8()..]
        ))
    }
    /// Dart-like named arguments are lowered directly to the existing UiNode tree.
    /// Child lists use a heap-backed stack just like the XML-oriented view parser.
    #[cfg(feature = "without-viewnxdart")]
    fn dart_node(&mut self) -> Result<UiNode> {
        Err("feature disabled by compiler profile: viewnxdart".into())
    }
    #[cfg(not(feature = "without-viewnxdart"))]
    fn dart_node(&mut self) -> Result<UiNode> {
        #[derive(Clone, Copy)]
        enum Part {
            Members,
            MemberEnd,
            Children,
            ChildEnd,
        }
        fn start(p: &mut Parser) -> Result<(UiNode, Part)> {
            let at = p.here();
            let name = p.component_name()?;
            let name = match name.as_str() {
                "If" => "if".into(),
                "Else" => "else".into(),
                "For" => "for".into(),
                "Slot" => "slot".into(),
                _ => name,
            };
            p.expect("(")?;
            let mut node = Parser::empty_ui_node(name)?;
            node.at = at;
            Ok((node, Part::Members))
        }
        let mut stack = vec![start(self)?];
        loop {
            let part = stack.last().ok_or("Dart view parser stack")?.1;
            match part {
                Part::Members => {
                    if self.sym(")") {
                        let (node, _) = stack.pop().unwrap();
                        if let Some((parent, _)) = stack.last_mut() {
                            parent.children.push(node);
                        } else {
                            return Ok(node);
                        }
                        continue;
                    }
                    let key = self.tag_name()?;
                    self.expect(":")?;
                    if key == "children" {
                        self.expect("[")?;
                        stack.last_mut().unwrap().1 = Part::Children;
                        continue;
                    }
                    if key == "child" {
                        stack.last_mut().unwrap().1 = Part::MemberEnd;
                        stack.push(start(self)?);
                        continue;
                    }
                    let expr = match self.peek().clone() {
                        Tok::Str(value) => {
                            self.next();
                            Self::quoted_ui_property(&key, &value)?
                        }
                        _ => self.expr(0)?,
                    };
                    let (node, part) = stack.last_mut().unwrap();
                    if key == "slot" {
                        if node.slot.is_some() {
                            return Err("duplicate slot assignment".into());
                        }
                        let value = literal_string(&expr)?;
                        if !valid_name(&value) {
                            return Err("invalid slot name".into());
                        }
                        node.slot = Some(value);
                    } else if key == "sensitive" {
                        let Expr::Val(Value::Bool(value)) = expr else {
                            return Err("sensitive must be a bool literal".into());
                        };
                        node.sensitive = value;
                    } else if let Some(event) = Self::camel_suffix(&key, "on") {
                        let (handler, args) = Self::ui_handler_expr(expr)?;
                        node.events.push((event, handler, args, vec![]));
                    } else if let Some(property) = Self::camel_suffix(&key, "bind") {
                        node.properties.push((property.clone(), expr.clone()));
                        node.twoway.push((property, "change".into(), expr));
                    } else {
                        node.properties.push((key, expr));
                    }
                    *part = Part::MemberEnd;
                }
                Part::MemberEnd => {
                    if self.sym(",") || self.peek() == &Tok::Sym(")") {
                        stack.last_mut().unwrap().1 = Part::Members;
                    } else {
                        return Err("expected comma or end of Dart component".into());
                    }
                }
                Part::Children => {
                    if self.sym("]") {
                        stack.last_mut().unwrap().1 = Part::MemberEnd;
                    } else {
                        stack.last_mut().unwrap().1 = Part::ChildEnd;
                        stack.push(start(self)?);
                    }
                }
                Part::ChildEnd => {
                    if self.sym(",") || self.peek() == &Tok::Sym("]") {
                        stack.last_mut().unwrap().1 = Part::Children;
                    } else {
                        return Err("expected comma or end of Dart child list".into());
                    }
                }
            }
        }
    }
    /// Parses an opening UI tag and its attributes. The flag marks a self-closing tag.
    #[cfg(not(feature = "without-viewnml"))]
    fn ui_node_head(&mut self) -> Result<(UiNode, bool)> {
        let at = self.here();
        self.expect("<")?;
        let component = self.component_name()?;
        if component.starts_with("_nexa_") {
            return Err("reserved UI name".into());
        }
        let mut n = UiNode {
            at,
            component,
            sensitive: false,
            slot: None,
            properties: vec![],
            events: vec![],
            conditions: vec![],
            twoway: vec![],
            children: vec![],
        };
        if n.component == "on" && self.sym(":") {
            let event = self.name()?;
            self.expect("=")?;
            self.expect("{")?;
            let handler = self.name()?;
            let arguments = if self.sym("(") {
                Some(self.args()?)
            } else {
                None
            };
            self.expect("}")?;
            self.expect("/")?;
            self.expect(">")?;
            n.component = "_nexa_event".into();
            n.events.push((event, handler, arguments, vec![]));
            return Ok((n, true));
        }
        loop {
            if self.sym("/") {
                self.expect(">")?;
                return Ok((n, true));
            }
            if self.sym(">") {
                break;
            }
            let key = self.tag_name()?;
            if key == "sensitive" {
                if n.sensitive {
                    return Err("duplicate sensitive attribute".into());
                }
                n.sensitive = true;
            } else if key == "on" && self.sym(":") {
                let event = self.name()?;
                self.expect("=")?;
                self.expect("{")?;
                let handler = self.name()?;
                let arguments = if self.sym("(") {
                    Some(self.args()?)
                } else {
                    None
                };
                self.expect("}")?;
                n.events.push((event, handler, arguments, vec![]));
            } else if let Some(event) = Self::camel_suffix(&key, "on") {
                self.expect("=")?;
                let expr = if self.sym("{") {
                    let e = self.expr(0)?;
                    self.expect("}")?;
                    e
                } else if let Tok::Str(value) = self.next() {
                    Self::quoted_ui_value(&value)?
                } else {
                    return Err("expected event binding".into());
                };
                let (handler, arguments) = Self::ui_handler_expr(expr)?;
                n.events.push((event, handler, arguments, vec![]));
            } else if key == "bind" && self.sym(":") {
                let property = self.name()?;
                let event = if self.sym(":") {
                    self.name()?
                } else {
                    "change".into()
                };
                self.expect("=")?;
                self.expect("{")?;
                let expr = self.expr(0)?;
                self.expect("}")?;
                n.properties.push((property.clone(), expr.clone()));
                n.twoway.push((property, event, expr));
            } else {
                self.expect("=")?;
                if key == "slot" {
                    if n.slot.is_some() {
                        return Err("duplicate slot assignment".into());
                    }
                    n.slot = Some(match self.next() {
                        Tok::Str(s) if valid_name(&s) => s,
                        _ => return Err("expected literal slot name".into()),
                    });
                } else {
                    let expr = if self.sym("{") {
                        let e = self.expr(0)?;
                        self.expect("}")?;
                        e
                    } else {
                        match self.next() {
                            Tok::Str(s) => Self::quoted_ui_property(&key, &s)?,
                            Tok::Num(v) => Expr::Val(Value::Int(v)),
                            Tok::Float(v) => Expr::FloatLiteral(v),
                            Tok::Word(s) if s == "true" || s == "false" => {
                                Expr::Val(Value::Bool(s == "true"))
                            }
                            _ => return Err("expected literal or binding".into()),
                        }
                    };
                    n.properties.push((key, expr));
                }
            }
        }
        Ok((n, false))
    }

    /// Parses UI elements with an explicit tree stack instead of the Rust call stack.
    #[cfg(feature = "without-viewnml")]
    fn ui_node(&mut self) -> Result<UiNode> {
        Err("feature disabled by compiler profile: viewnml".into())
    }
    #[cfg(not(feature = "without-viewnml"))]
    fn ui_node(&mut self) -> Result<UiNode> {
        let (root, closed) = self.ui_node_head()?;
        if closed {
            return Ok(root);
        }
        let mut stack: Vec<(UiNode, Vec<Expr>)> = vec![(root, vec![])];
        loop {
            if self.peek() == &Tok::Sym("<") && self.t.get(self.p + 1) == Some(&Tok::Sym("/")) {
                self.next();
                self.next();
                let closing = self.component_name()?;
                self.expect(">")?;
                let (mut finished, content) = stack.pop().ok_or("UI stack underflow")?;
                if closing != finished.component {
                    return Err("mismatched UI closing tag".into());
                }
                if !content.is_empty() {
                    finished
                        .properties
                        .push(("text".into(), Expr::Text(content)));
                }
                if let Some((parent, _)) = stack.last_mut() {
                    parent.children.push(finished);
                } else {
                    return Ok(finished);
                }
                continue;
            }
            let (node, content) = stack.last_mut().ok_or("UI stack underflow")?;
            if node.component == "if" && node.children.last().is_some_and(|c| c.component == "else")
            {
                return Err("else must be the final child of if".into());
            }
            if self.peek() == &Tok::Sym("<") {
                let (child, closed) = self.ui_node_head()?;
                if closed {
                    node.children.push(child);
                } else {
                    stack.push((child, vec![]));
                }
            } else if self.sym("{") {
                let e = self.expr(0)?;
                self.expect("}")?;
                content.push(e);
            } else if let Tok::Text(s) = self.peek().clone() {
                self.next();
                content.push(Expr::Val(Value::text(&s)?));
            } else {
                return Err("expected child component, text, binding or closing tag".into());
            }
        }
    }
    /// Parses brace-delimited statements using a heap-allocated continuation stack.
    /// Nested if/range/switch bodies do not consume additional Rust call frames.
    fn block(&mut self) -> Result<Vec<Statement>> {
        enum Frame {
            Body(Vec<Statement>),
            If {
                at: At,
                /// Of the part being read, unless it is the last `else`.
                condition: Option<(At, Expr)>,
                branches: Vec<Branch>,
            },
            Range {
                at: At,
                names: Vec<(String, Type)>,
                source: Expr,
            },
            InstanceHandler {
                at: At,
                receiver: String,
                event: String,
                params: Vec<(String, Type)>,
                asynchronous: bool,
            },
            Loop {
                at: At,
                init: Vec<Statement>,
                condition: Expr,
                post: Vec<Statement>,
                kind: nexa::execution::LoopKind,
            },
            Switch {
                at: At,
                source: Expr,
                cases: Vec<(Vec<Expr>, Vec<Statement>)>,
                default: Vec<Statement>,
                has_default: bool,
                pending: Option<(Option<Vec<Expr>>, Vec<Statement>)>,
            },
        }
        fn append(stack: &mut [Frame], at: At, what: Stmt) -> Result<()> {
            let stmt = Statement { at, what };
            match stack.last_mut() {
                Some(Frame::Body(body)) => body.push(stmt),
                Some(Frame::Switch {
                    pending: Some((_, body)),
                    ..
                }) => body.push(stmt),
                _ => return Err("internal parser statement stack".into()),
            }
            Ok(())
        }
        fn finish_case(frame: &mut Frame) {
            if let Frame::Switch {
                cases,
                default,
                pending,
                ..
            } = frame
            {
                if let Some((labels, body)) = pending.take() {
                    if let Some(labels) = labels {
                        cases.push((labels, body));
                    } else {
                        *default = body;
                    }
                }
            }
        }
        self.expect("{")?;
        let mut stack = vec![Frame::Body(vec![])];
        loop {
            if matches!(stack.last(), Some(Frame::Body(_))) && self.sym("}") {
                let Frame::Body(body) = stack.pop().ok_or("parser block stack")? else {
                    unreachable!()
                };
                match stack.last() {
                    None => return Ok(body),
                    Some(Frame::InstanceHandler { .. }) => {
                        let Frame::InstanceHandler {
                            at,
                            receiver,
                            event,
                            params,
                            asynchronous,
                        } = stack.pop().unwrap()
                        else {
                            unreachable!()
                        };
                        let name = format!(
                            "_nexa_instance_handler_{}_{}",
                            self.instance_handler_prefix,
                            self.instance_handlers.len()
                        );
                        self.instance_handlers.push(Decl {
                            at,
                            name: name.clone(),
                            method: None,
                            generic: vec![],
                            exported: false,
                            asynchronous,
                            params,
                            result: None,
                            body,
                        });
                        append(
                            &mut stack,
                            at,
                            Stmt::InstanceSubscribe(receiver, event, name),
                        )?;
                    }
                    Some(Frame::Range { .. }) => {
                        let Frame::Range { at, names, source } = stack.pop().unwrap() else {
                            unreachable!()
                        };
                        append(&mut stack, at, Stmt::Range(names, source, body))?;
                    }
                    Some(Frame::Loop { .. }) => {
                        let Frame::Loop {
                            at,
                            init,
                            condition,
                            post,
                            kind,
                        } = stack.pop().unwrap()
                        else {
                            unreachable!()
                        };
                        append(
                            &mut stack,
                            at,
                            Stmt::Loop(init, condition, post, body, kind),
                        )?;
                    }
                    Some(Frame::If { .. }) => {
                        let Some(Frame::If {
                            at,
                            condition,
                            mut branches,
                        }) = stack.pop()
                        else {
                            return Err("internal parser if stack".into());
                        };
                        let Some((from, condition)) = condition else {
                            append(&mut stack, at, Stmt::If(branches, body))?;
                            continue;
                        };
                        branches.push((from, condition, body));
                        let short = self.word("elseif");
                        if !short && !self.word("else") {
                            append(&mut stack, at, Stmt::If(branches, vec![]))?;
                            continue;
                        }
                        let from = self.here();
                        let condition = if short || self.word("if") {
                            Some((from, self.expr(0)?))
                        } else {
                            None
                        };
                        self.expect("{")?;
                        stack.push(Frame::If {
                            at,
                            condition,
                            branches,
                        });
                        stack.push(Frame::Body(vec![]));
                    }
                    _ => return Err("internal parser block parent".into()),
                }
                continue;
            }
            if matches!(stack.last(), Some(Frame::Switch { .. })) {
                if self.sym("}") {
                    finish_case(stack.last_mut().unwrap());
                    let Frame::Switch {
                        at,
                        source,
                        cases,
                        default,
                        ..
                    } = stack.pop().unwrap()
                    else {
                        unreachable!()
                    };
                    append(&mut stack, at, Stmt::Switch(source, cases, default))?;
                    continue;
                }
                if self.word("case") {
                    if matches!(
                        stack.last(),
                        Some(Frame::Switch {
                            has_default: true,
                            ..
                        })
                    ) {
                        return Err("default must be last".into());
                    }
                    finish_case(stack.last_mut().unwrap());
                    let mut labels = vec![self.expr(0)?];
                    while self.sym(",") {
                        labels.push(self.expr(0)?);
                    }
                    self.expect(":")?;
                    if let Some(Frame::Switch { pending, .. }) = stack.last_mut() {
                        *pending = Some((Some(labels), vec![]));
                    }
                    continue;
                }
                if self.word("default") {
                    if matches!(
                        stack.last(),
                        Some(Frame::Switch {
                            has_default: true,
                            ..
                        })
                    ) {
                        return Err("duplicate default".into());
                    }
                    finish_case(stack.last_mut().unwrap());
                    self.expect(":")?;
                    if let Some(Frame::Switch {
                        has_default,
                        pending,
                        ..
                    }) = stack.last_mut()
                    {
                        *has_default = true;
                        *pending = Some((None, vec![]));
                    }
                    continue;
                }
                if matches!(stack.last(), Some(Frame::Switch { pending: None, .. })) {
                    return Err("expected case or default".into());
                }
            }
            if self.peek() == &Tok::End {
                return Err(if matches!(stack.last(), Some(Frame::Switch { .. })) {
                    "unterminated switch"
                } else {
                    "unterminated block"
                }
                .into());
            }
            let at = self.here();
            if let Tok::Directive(text) = self.peek().clone() {
                self.next();
                if let Some(entry) = text.strip_prefix("registryl ") {
                    let mut a = Ast::default();
                    Self::registry_entry(entry, &mut a, &self.disabled_features)?;
                    if !a.host_functions.is_empty()
                        || !a.host_events.is_empty()
                        || !a.host_components.is_empty()
                    {
                        return Err("host declarations belong at module scope".into());
                    }
                    append(
                        &mut stack,
                        at,
                        Stmt::Registry(a.nsi_functions, a.nsi_events),
                    )?;
                } else if let Some(instruction) = text.strip_prefix("opcodel ") {
                    append(&mut stack, at, Stmt::InlineOpcode(instruction.to_owned()))?;
                } else {
                    return Err("invalid function directive".into());
                }
            } else if matches!(self.peek(), Tok::Word(w) if w == "onevent" || w == "async" && matches!(self.t.get(self.p + 1), Some(Tok::Word(next)) if next == "onevent"))
            {
                let asynchronous = self.word("async");
                if !self.word("onevent") {
                    return Err("expected onevent".into());
                }
                self.require_feature("events.struct")?;
                if asynchronous {
                    self.require_feature("async")?;
                }
                let receiver = self.name()?;
                self.expect(".")?;
                let (receiver, event) = self.instance_event_path(receiver)?;
                let params = self.params()?;
                let mut seen = BTreeSet::new();
                if params.iter().any(|(name, _)| !seen.insert(name)) {
                    return Err("duplicate instance event parameter".into());
                }
                self.expect("{")?;
                stack.push(Frame::InstanceHandler {
                    at,
                    receiver,
                    event,
                    params,
                    asynchronous,
                });
                stack.push(Frame::Body(vec![]));
            } else if self.word("if") {
                let condition = self.expr(0)?;
                self.expect("{")?;
                stack.push(Frame::If {
                    at,
                    condition: Some((at, condition)),
                    branches: vec![],
                });
                stack.push(Frame::Body(vec![]));
            } else if self.word("for") {
                let saved = self.p;
                // A range header declares its index/key and optional value explicitly.
                let range = (|| -> Result<Vec<(String, Type)>> {
                    let t = self.ty()?;
                    let mut names = vec![(self.name()?, t)];
                    if self.sym(",") {
                        let t = self.ty()?;
                        names.push((self.name()?, t));
                    }
                    self.expect("=")?;
                    if !self.word("range") {
                        return Err("expected range".into());
                    }
                    Ok(names)
                })();
                if let Ok(names) = range {
                    self.require_feature("loop.range")?;
                    #[cfg(feature = "without-loop-range")]
                    return Err("feature disabled by compiler profile: loop.range".into());
                    #[cfg(not(feature = "without-loop-range"))]
                    {
                        let source = self.expr(0)?;
                        stack.push(Frame::Range { at, names, source });
                    }
                } else {
                    self.p = saved;
                    let mut init = vec![];
                    let mut post = vec![];
                    use nexa::execution::LoopKind;
                    let kind: LoopKind;
                    let condition: Expr = if self.peek() == &Tok::Sym("{") {
                        self.require_feature("loop.unlimited")?;
                        #[cfg(feature = "without-loop-unlimited")]
                        return Err("feature disabled by compiler profile: loop.unlimited".into());
                        #[cfg(not(feature = "without-loop-unlimited"))]
                        {
                            kind = LoopKind::Unlimited;
                            Expr::Val(Value::Bool(true))
                        }
                    } else {
                        let first_at = self.here();
                        let first = if self.sym(";") {
                            None
                        } else {
                            Some(self.stmt_leaf()?)
                        };
                        if first.is_none() || self.sym(";") {
                            self.require_feature("loop.for")?;
                            #[cfg(feature = "without-loop-for")]
                            return Err("feature disabled by compiler profile: loop.for".into());
                            #[cfg(not(feature = "without-loop-for"))]
                            {
                                kind = LoopKind::For;
                                if let Some(s) = first {
                                    if !matches!(
                                        s,
                                        Stmt::Let(..)
                                            | Stmt::MultiLet(..)
                                            | Stmt::Set(..)
                                            | Stmt::MultiSet(..)
                                            | Stmt::Assign(..)
                                            | Stmt::Eval(..)
                                    ) {
                                        return Err("invalid for initializer".into());
                                    }
                                    init.push(Statement {
                                        at: first_at,
                                        what: s,
                                    });
                                }
                                let condition = if self.sym(";") {
                                    Expr::Val(Value::Bool(true))
                                } else {
                                    let e = self.expr(0)?;
                                    self.expect(";")?;
                                    e
                                };
                                if self.peek() != &Tok::Sym("{") {
                                    let update_at = self.here();
                                    let update = self.stmt_leaf()?;
                                    if !matches!(
                                        update,
                                        Stmt::Set(..)
                                            | Stmt::MultiSet(..)
                                            | Stmt::Assign(..)
                                            | Stmt::Eval(..)
                                    ) {
                                        return Err("invalid for update".into());
                                    }
                                    post.push(Statement {
                                        at: update_at,
                                        what: update,
                                    });
                                }
                                condition
                            }
                        } else if let Some(Stmt::Eval(e)) = first {
                            self.require_feature("loop.conditional")?;
                            #[cfg(feature = "without-loop-conditional")]
                            return Err(
                                "feature disabled by compiler profile: loop.conditional".into()
                            );
                            #[cfg(not(feature = "without-loop-conditional"))]
                            {
                                kind = LoopKind::Conditional;
                                e
                            }
                        } else {
                            return Err("expected loop condition or three-part for header".into());
                        }
                    };
                    stack.push(Frame::Loop {
                        at,
                        init,
                        condition,
                        post,
                        kind,
                    });
                }
                self.expect("{")?;
                stack.push(Frame::Body(vec![]));
            } else if self.word("switch") {
                let source = self.expr(0)?;
                self.expect("{")?;
                stack.push(Frame::Switch {
                    at,
                    source,
                    cases: vec![],
                    default: vec![],
                    has_default: false,
                    pending: None,
                });
            } else {
                let stmt = self.stmt_leaf()?;
                append(&mut stack, at, stmt)?;
                self.expect(";")?;
            }
        }
    }
    // The final segment is the event; preceding segments are a local record path.
    fn instance_event_path(&mut self, mut receiver: String) -> Result<(String, String)> {
        let mut member = self.name()?;
        while self.sym(".") {
            receiver.push('.');
            receiver.push_str(&member);
            member = self.name()?;
        }
        Ok((receiver, member))
    }
    /// Parses a statement that does not own another statement block.
    fn stmt_leaf(&mut self) -> Result<Stmt> {
        if self.word("emit") {
            let name = self.qualified_name()?;
            if self.sym(".") {
                self.require_feature("events.struct")?;
                if name.contains('.') {
                    return Err("instance event receiver must be a local variable".into());
                }
                let (receiver, event) = self.instance_event_path(name)?;
                self.expect("(")?;
                return Ok(Stmt::InstanceEmit(receiver, event, self.args()?));
            }
            self.require_feature("events")?;
            self.expect("(")?;
            return Ok(Stmt::Emit(name, self.args()?));
        }
        if self.word("break") {
            return Ok(Stmt::Break);
        }
        if self.word("continue") {
            return Ok(Stmt::Continue);
        }
        if self.word("const") {
            let (n, t, e) = self.constant()?;
            return Ok(Stmt::Const(n, t, e));
        }
        if self.word("return") {
            return Ok(Stmt::Return(
                if matches!(self.peek(), Tok::Sym("}" | ";"))
                    || matches!(self.peek(), Tok::Word(w) if w == "case" || w == "default")
                {
                    None
                } else {
                    Some(self.expr_list()?)
                },
            ));
        }
        if self.word("defer") {
            return Ok(Stmt::Defer(self.expr(0)?));
        }
        let saved = self.p;
        let declaration = (|| -> Result<Vec<(String, Type)>> {
            let ty = self.ty()?;
            let mut names = vec![(self.name()?, ty)];
            while self.sym(",") {
                let ty = self.ty()?;
                names.push((self.name()?, ty));
            }
            if !matches!(self.peek(), Tok::Sym("=" | ";")) {
                return Err("not a typed declaration".into());
            }
            Ok(names)
        })();
        if let Ok(mut names) = declaration {
            if names.len() == 1 {
                let (name, ty) = names.pop().unwrap();
                let value = if self.sym("=") {
                    Some(self.expr(0)?)
                } else {
                    None
                };
                return Ok(Stmt::Let(name, ty, value));
            }
            self.expect("=")?;
            return Ok(Stmt::MultiLet(names, self.expr_list()?));
        }
        self.p = saved;
        if matches!(self.peek(), Tok::Word(_)) && self.t.get(self.p + 1) == Some(&Tok::Sym(",")) {
            let mut ns = vec![self.name()?];
            while self.sym(",") {
                ns.push(self.name()?);
            }
            self.expect("=")?;
            return Ok(Stmt::MultiSet(ns, self.expr_list()?));
        }
        if let (Tok::Word(n), Some(Tok::Sym(op))) = (self.peek().clone(), self.t.get(self.p + 1)) {
            let op = *op;
            if ["=", "++", "--"].contains(&op) {
                self.name()?;
                self.next();
                return Ok(match op {
                    "=" => Stmt::Set(n, self.expr(0)?),
                    // `++` and `--` stay operators of their own until the type of
                    // the variable is known, so that their one has that type.
                    _ => Stmt::Set(n.clone(), Expr::Unary(op, Box::new(Expr::Name(n)))),
                });
            }
        }
        let left = self.expr(0)?;
        if self.sym("=") {
            let right = self.expr(0)?;
            if !matches!(&left, Expr::Field(..) | Expr::Index(..)) {
                return Err("invalid assignment target".into());
            }
            return Ok(Stmt::Assign(left, right));
        }
        Ok(Stmt::Eval(left))
    }
    /// Parses one expression or a comma-separated tuple expression.
    ///
    /// Returns `Result<Expr>`; advances the cursor and rejects invalid expressions or excessive
    /// tuple arity.
    fn expr_list(&mut self) -> Result<Expr> {
        let first = self.expr(0)?;
        if !self.sym(",") {
            return Ok(first);
        }
        let mut items = vec![first];
        loop {
            items.push(self.expr(0)?);
            if !self.sym(",") {
                break;
            }
        }
        Ok(Expr::Tuple(items))
    }
    /// Parses arguments after an opening parenthesis has been consumed.
    ///
    /// Returns `Result<Vec<Expr>>` in source order and consumes the closing parenthesis.
    /// Rejects malformed arguments or excessive argument counts.
    fn args(&mut self) -> Result<Vec<Expr>> {
        let mut args = vec![];
        if !self.sym(")") {
            loop {
                args.push(self.expr(0)?);
                if self.sym(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        Ok(args)
    }
    /// Parses expressions using a heap-allocated continuation stack. Every nested expression,
    /// including call arguments, literals and indexing, uses the same worklist; no Rust parser
    /// call frame is needed for additional syntax depth.
    fn expr(&mut self, min: u8) -> Result<Expr> {
        enum Call {
            Function(Option<String>, String),
            Method(Expr, String),
            Generic(String, Vec<Type>),
        }
        enum Step {
            Start(u8),
            Continue(u8),
            Unary(u8, &'static str),
            Await(u8),
            Binary(u8, Expr, &'static str),
            Index(u8, Expr),
            SliceUpper(u8, Expr, Expr),
            Parenthesized(u8, Vec<Expr>),
            Arguments(u8, Call, Vec<Expr>),
            Record(u8, Type, Vec<(String, Expr)>, String),
            Aggregate(u8, Type, Vec<Expr>, bool),
            AggregateValue(u8, Type, Vec<Expr>),
        }
        let mut work = vec![Step::Start(min)];
        let mut values = Vec::<Expr>::new();
        while let Some(step) = work.pop() {
            match step {
                Step::Start(min) => match self.next() {
                    Tok::Num(n) => {
                        values.push(Expr::Val(Value::Int(n)));
                        work.push(Step::Continue(min));
                    }
                    Tok::Float(n) => {
                        values.push(Expr::FloatLiteral(n));
                        work.push(Step::Continue(min));
                    }
                    Tok::Str(s) => {
                        values.push(Expr::Val(Value::text(&s)?));
                        work.push(Step::Continue(min));
                    }
                    Tok::Word(s) if s == "true" || s == "false" => {
                        values.push(Expr::Val(Value::Bool(s == "true")));
                        work.push(Step::Continue(min));
                    }
                    Tok::Word(s) if s == "nil" => {
                        values.push(Expr::Val(Value::Error(None)));
                        work.push(Step::Continue(min));
                    }
                    #[cfg(any(feature = "without-await", feature = "without-async"))]
                    Tok::Word(s) if s == "await" => {
                        return Err("feature disabled by compiler profile: await".into())
                    }
                    #[cfg(not(any(feature = "without-await", feature = "without-async")))]
                    Tok::Word(s) if s == "await" => {
                        self.require_feature("await")?;
                        work.push(Step::Await(min));
                        work.push(Step::Start(7));
                    }
                    Tok::Word(s) if s == "none" => {
                        self.expect("(")?;
                        let t = self.ty()?;
                        self.expect(")")?;
                        values.push(Expr::None(t));
                        work.push(Step::Continue(min));
                    }
                    Tok::Word(ref s)
                        if (self.peek() == &Tok::Sym("[") && {
                            let saved = self.p;
                            self.p -= 1;
                            let builtin = matches!(
                                s.as_str(),
                                "int" | "byte" | "bool" | "string" | "float64" | "error"
                            ) || FloatWidth::named(s).is_some()
                                || s.as_bytes().first().is_some_and(u8::is_ascii_uppercase);
                            let empty_brackets = self.t.get(self.p + 2) == Some(&Tok::Sym("]"));
                            // A literal type ends in `{`, possibly after more `[...]`.
                            let may_be_literal = matches!(
                                self.after_brackets(self.p + 1),
                                Some(Tok::Sym("{" | "["))
                            );
                            let found = may_be_literal
                                && (builtin || empty_brackets)
                                && self.ty().is_ok()
                                && self.peek() == &Tok::Sym("{");
                            self.p = saved;
                            found
                        }) || self.library_generic_literal_ahead() =>
                    {
                        self.p -= 1;
                        let t = self.ty()?;
                        self.expect("{")?;
                        if self.sym("}") {
                            values.push(Expr::Aggregate(t, vec![]));
                            work.push(Step::Continue(min));
                        } else if matches!(&t, Type::Struct(..))
                            && matches!(self.peek(), Tok::Word(_))
                            && self.t.get(self.p + 1) == Some(&Tok::Sym(":"))
                        {
                            let n = self.name()?;
                            self.expect(":")?;
                            work.push(Step::Record(min, t, vec![], n));
                            work.push(Step::Start(0));
                        } else {
                            let map = matches!(&t, Type::Map(..));
                            work.push(Step::Aggregate(min, t, vec![], map));
                            work.push(Step::Start(0));
                        }
                    }
                    Tok::Word(s) if s == "map" => {
                        self.p -= 1;
                        let t = self.ty()?;
                        self.expect("{")?;
                        if self.sym("}") {
                            values.push(Expr::Aggregate(t, vec![]));
                            work.push(Step::Continue(min));
                        } else {
                            let map = matches!(&t, Type::Map(..));
                            work.push(Step::Aggregate(min, t, vec![], map));
                            work.push(Step::Start(0));
                        }
                    }
                    Tok::Word(s) => {
                        let (alias, s) = if self.sym("::") {
                            (Some(s), self.name()?)
                        } else {
                            (None, s)
                        };
                        if let Some(prefix) = &alias {
                            if self.sym("::") {
                                values.push(Expr::Name(format!("{prefix}.{s}.{}", self.name()?)));
                                work.push(Step::Continue(min));
                                continue;
                            }
                        }
                        if self.sym("(") {
                            // The bare map type is otherwise parsed as an aggregate expression.
                            if alias.is_none()
                                && s == "vm_feature_available"
                                && matches!(self.peek(), Tok::Word(w) if w == "map")
                                && self.t.get(self.p + 1) == Some(&Tok::Sym(")"))
                            {
                                self.next();
                                self.expect(")")?;
                                values.push(Expr::Call(alias, s, vec![Expr::Name("map".into())]));
                                work.push(Step::Continue(min));
                            } else if self.sym(")") {
                                values.push(Expr::Call(alias, s, vec![]));
                                work.push(Step::Continue(min));
                            } else {
                                work.push(Step::Arguments(min, Call::Function(alias, s), vec![]));
                                work.push(Step::Start(0));
                            }
                        } else if self.peek() == &Tok::Sym("{")
                            && matches!(self.t.get(self.p + 1), Some(Tok::Word(w)) if w != "default" && w != "case")
                            && self.t.get(self.p + 2) == Some(&Tok::Sym(":"))
                        {
                            self.next();
                            let n = self.name()?;
                            self.expect(":")?;
                            let name = match alias {
                                Some(a) => format!("{a}.{s}"),
                                None => s,
                            };
                            work.push(Step::Record(
                                min,
                                Type::Struct(name, vec![].into()),
                                vec![],
                                n,
                            ));
                            work.push(Step::Start(0));
                        } else {
                            values.push(Expr::Name(match alias {
                                Some(a) => format!("{a}.{s}"),
                                None => s,
                            }));
                            work.push(Step::Continue(min));
                        }
                    }
                    Tok::Sym("(") => {
                        work.push(Step::Parenthesized(min, vec![]));
                        work.push(Step::Start(0));
                    }
                    Tok::MinInt => return Err("integer out of range".into()),
                    Tok::Sym("-") if self.peek() == &Tok::MinInt => {
                        self.next();
                        values.push(Expr::Val(Value::Int(i64::MIN)));
                        work.push(Step::Continue(min));
                    }
                    Tok::Sym(op @ ("-" | "!")) => {
                        work.push(Step::Unary(min, op));
                        work.push(Step::Start(7));
                    }
                    t => return Err(format!("expected expression, got {t}")),
                },
                Step::Continue(min) => {
                    let left = values.pop().ok_or("expression stack")?;
                    if self.sym(".") {
                        let name = self.name()?;
                        if self.sym("(") {
                            self.require_feature("methods")?;
                            let call = Call::Method(left, name);
                            if self.sym(")") {
                                values.push(match call {
                                    Call::Function(alias, name) => Expr::Call(alias, name, vec![]),
                                    Call::Method(receiver, name) => {
                                        Expr::Method(Box::new(receiver), name, vec![])
                                    }
                                    Call::Generic(..) => unreachable!(),
                                });
                                work.push(Step::Continue(min));
                            } else {
                                work.push(Step::Arguments(min, call, vec![]));
                                work.push(Step::Start(0));
                            }
                        } else {
                            values.push(Expr::Field(Box::new(left), name));
                            work.push(Step::Continue(min));
                        }
                    } else if self.sym("[") {
                        // The generic-call probe is deliberately speculative, as before.
                        let saved = self.p;
                        let may_call = self.after_brackets(saved - 1) == Some(&Tok::Sym("("));
                        let attempt = (|| -> Result<Vec<Type>> {
                            if !may_call {
                                return Err("not a generic call".into());
                            }
                            let mut ts = vec![self.ty()?];
                            while self.sym(",") {
                                ts.push(self.ty()?);
                            }
                            self.expect("]")?;
                            self.expect("(")?;
                            Ok(ts)
                        })();
                        let name = match &left {
                            Expr::Name(n) => Some(n.clone()),

                            _ => None,
                        };
                        if let (Some(name), Ok(types)) = (name, attempt) {
                            self.require_feature("generics")?;
                            if self.sym(")") {
                                values.push(Expr::GenericCall(name, types, vec![]));
                                work.push(Step::Continue(min));
                            } else {
                                work.push(Step::Arguments(min, Call::Generic(name, types), vec![]));
                                work.push(Step::Start(0));
                            }
                        } else {
                            self.p = saved;
                            if self.sym(":") {
                                let start = Expr::Val(Value::Int(0));
                                if self.sym("]") {
                                    values.push(Expr::SliceEnd(Box::new(left), Box::new(start)));
                                    work.push(Step::Continue(min));
                                } else {
                                    work.push(Step::SliceUpper(min, left, start));
                                    work.push(Step::Start(0));
                                }
                            } else {
                                work.push(Step::Index(min, left));
                                work.push(Step::Start(0));
                            }
                        }
                    } else {
                        let op = match self.peek() {
                            Tok::Sym(s) => *s,
                            _ => "",
                        };
                        let prec = match op {
                            "||" => 1,
                            "&&" => 2,
                            "==" | "!=" => 3,
                            "<" | "<=" | ">" | ">=" => 4,
                            "+" | "-" => 5,
                            "*" | "/" | "%" => 6,
                            _ => 0,
                        };
                        if prec == 0 || prec < min {
                            values.push(left);
                        } else {
                            self.next();
                            work.push(Step::Binary(min, left, op));
                            work.push(Step::Start(prec + 1));
                        }
                    }
                }
                Step::Unary(min, op) => {
                    let expr = values.pop().ok_or("expression stack")?;
                    // `-1` is a literal, so it converts to byte or float types like `1`.
                    // The negation of the smallest int stays an operation and overflows.
                    let negated = match &expr {
                        Expr::Val(Value::Int(n)) if op == "-" => n.checked_neg(),
                        _ => None,
                    };
                    values.push(match negated {
                        Some(n) => Expr::Val(Value::Int(n)),
                        None => Expr::Unary(op, Box::new(expr)),
                    });
                    work.push(Step::Continue(min));
                }
                Step::Await(min) => {
                    let expr = values.pop().ok_or("expression stack")?;
                    values.push(Expr::Await(Box::new(expr)));
                    work.push(Step::Continue(min));
                }
                Step::Binary(min, left, op) => {
                    let right = values.pop().ok_or("expression stack")?;
                    values.push(Expr::Binary(op, Box::new(left), Box::new(right)));
                    work.push(Step::Continue(min));
                }
                Step::Index(min, left) => {
                    let index = values.pop().ok_or("expression stack")?;
                    if self.sym(":") {
                        if self.sym("]") {
                            values.push(Expr::SliceEnd(Box::new(left), Box::new(index)));
                            work.push(Step::Continue(min));
                        } else {
                            work.push(Step::SliceUpper(min, left, index));
                            work.push(Step::Start(0));
                        }
                    } else {
                        self.expect("]")?;
                        values.push(Expr::Index(Box::new(left), Box::new(index)));
                        work.push(Step::Continue(min));
                    }
                }
                Step::SliceUpper(min, left, start) => {
                    let end = values.pop().ok_or("expression stack")?;
                    self.expect("]")?;
                    values.push(Expr::Call(None, "slice".into(), vec![left, start, end]));
                    work.push(Step::Continue(min));
                }
                Step::Parenthesized(min, mut items) => {
                    items.push(values.pop().ok_or("expression stack")?);
                    if self.sym(",") {
                        work.push(Step::Parenthesized(min, items));
                        work.push(Step::Start(0));
                    } else {
                        self.expect(")")?;
                        values.push(if items.len() == 1 {
                            items.pop().unwrap()
                        } else {
                            Expr::Tuple(items)
                        });
                        work.push(Step::Continue(min));
                    }
                }
                Step::Arguments(min, call, mut args) => {
                    args.push(values.pop().ok_or("expression stack")?);
                    if self.sym("...") {
                        if !matches!(&call, Call::Function(None, name) if name == "append")
                            || args.len() != 2
                        {
                            return Err("spread requires append(slice, slice... )".into());
                        }
                        self.expect(")")?;
                        let source = args.pop().ok_or("append source")?;
                        let dest = args.pop().ok_or("append destination")?;
                        values.push(Expr::AppendSpread(Box::new(dest), Box::new(source)));
                        work.push(Step::Continue(min));
                    } else if self.sym(")") {
                        values.push(match call {
                            Call::Function(alias, name) => Expr::Call(alias, name, args),
                            Call::Method(receiver, name) => {
                                Expr::Method(Box::new(receiver), name, args)
                            }
                            Call::Generic(name, types) => Expr::GenericCall(name, types, args),
                        });
                        work.push(Step::Continue(min));
                    } else {
                        self.expect(",")?;
                        work.push(Step::Arguments(min, call, args));
                        work.push(Step::Start(0));
                    }
                }
                Step::Record(min, name, mut fields, field) => {
                    fields.push((field, values.pop().ok_or("expression stack")?));
                    if self.sym("}") {
                        values.push(Expr::Record(name, fields));
                        work.push(Step::Continue(min));
                    } else {
                        self.expect(",")?;
                        if self.sym("}") {
                            values.push(Expr::Record(name, fields));
                            work.push(Step::Continue(min));
                        } else {
                            let field = self.name()?;
                            self.expect(":")?;
                            work.push(Step::Record(min, name, fields, field));
                            work.push(Step::Start(0));
                        }
                    }
                }
                Step::Aggregate(min, ty, mut args, map) => {
                    args.push(values.pop().ok_or("expression stack")?);
                    if map {
                        self.expect(":")?;
                        work.push(Step::AggregateValue(min, ty, args));
                        work.push(Step::Start(0));
                    } else if self.sym("}") {
                        values.push(Expr::Aggregate(ty, args));
                        work.push(Step::Continue(min));
                    } else {
                        self.expect(",")?;
                        if self.sym("}") {
                            values.push(Expr::Aggregate(ty, args));
                            work.push(Step::Continue(min));
                        } else {
                            work.push(Step::Aggregate(min, ty, args, false));
                            work.push(Step::Start(0));
                        }
                    }
                }
                Step::AggregateValue(min, ty, mut args) => {
                    args.push(values.pop().ok_or("expression stack")?);
                    if self.sym("}") {
                        values.push(Expr::Aggregate(ty, args));
                        work.push(Step::Continue(min));
                    } else {
                        self.expect(",")?;
                        if self.sym("}") {
                            values.push(Expr::Aggregate(ty, args));
                            work.push(Step::Continue(min));
                        } else {
                            work.push(Step::Aggregate(min, ty, args, true));
                            work.push(Step::Start(0));
                        }
                    }
                }
            }
        }
        if values.len() != 1 {
            return Err("invalid expression".into());
        }
        values.pop().ok_or_else(|| "invalid expression".into())
    }
}
/// Symbol tables, imports and component context shared by bytecode generation.
struct Env<'a> {
    disabled_features: &'a [String],
    events: &'a [ui::EventDef],
    module_events: &'a [nexa::execution::ModuleEvent],
    struct_events: &'a [nexa::execution::StructEvents],
    constants: &'a BTreeMap<String, Value>,
    functions: &'a BTreeMap<String, (Id, Signature)>,
    async_ids: &'a BTreeSet<Id>,
    states: &'a BTreeMap<String, (u64, Type)>,
    libraries: &'a BTreeMap<String, Module>,
    allowed: &'a BTreeMap<String, String>,
    imports: &'a mut Vec<Import>,
    slice_helpers: &'a mut Vec<Function>,
    registry: &'a contracts::Registry,
    nsi_functions: &'a BTreeMap<String, NsiFunction>,
    nsi_events: &'a BTreeMap<String, NsiEvent>,
    dynlib_functions: &'a BTreeMap<String, DynFunction>,
    hosts: &'a mut Vec<HostFunction>,
    computed: &'a BTreeMap<String, Expr>,
    types: &'a BTreeMap<String, Type>,
    readonly: &'a BTreeSet<String>,
    owner: Option<Id>,
    /// Lines of the `#jit` blocks: source number, first and last line.
    jit_blocks: &'a [(u32, u32, u32)],
    /// Indices of the `#jit` blocks that marked code.
    jit_used: &'a std::cell::RefCell<BTreeSet<usize>>,
}
/// Pending branch locations for the current breakable or continuable construct.
struct Control {
    breaks: Vec<usize>,
    continues: Option<Vec<usize>>,
    // Named locals allocated at or after this slot belong to the body.
    local_floor: usize,
}
/// Per-function bytecode emitter with local types and control-flow state.
struct Generator<'a, 'b> {
    env: &'a mut Env<'b>,
    local_nsi_functions: BTreeMap<String, NsiFunction>,
    local_nsi_events: BTreeMap<String, NsiEvent>,
    instance_names: BTreeSet<String>,
    // Hidden reference slots keyed by the local storage slot and field path.
    nested_instances: BTreeMap<(u64, Vec<u64>), u64>,
    nested_method_paths: BTreeSet<(String, String)>,
    nested_assignment_root: Option<u64>,
    names: BTreeMap<String, (u64, Type)>,
    constants: BTreeMap<String, Value>,
    locals: Vec<Type>,
    code: Vec<Op>,
    loop_regions: Vec<(u64, u64, nexa::execution::LoopKind)>,
    result: Option<Type>,
    pure: bool,
    asynchronous: bool,
    expanding: Vec<String>,
    replay: Option<std::vec::IntoIter<Option<Type>>>,
    control: Vec<Control>,
    /// Inside code marked for the JIT; `JitEnd` is still to be written.
    jit_open: bool,
    /// The whole function is marked: its region reaches to the end.
    jit_whole: bool,
}
/// Checks whether `actual` (`Option<Type>`, absent for a void expression) exactly equals
/// `expected` (`Type`).
///
/// Returns `Result<()>` or an error describing the mismatch. Does not emit bytecode or mutate
/// compiler state.
fn require(actual: Option<Type>, expected: Type) -> Result<()> {
    if actual.as_ref() == Some(&expected) {
        Ok(())
    } else {
        Err(format!(
            "expected {}, got {}",
            written(&expected, 0),
            actual.map_or_else(|| "no value".into(), |ty| written(&ty, 0))
        ))
    }
}
/// A type as a program writes it, for error messages. `depth` cuts off long nestings.
fn written(ty: &Type, depth: usize) -> String {
    if depth > 6 {
        return "…".into();
    }
    let part = |ty: &Type| written(ty, depth + 1);
    let list = |types: &[Type]| types.iter().map(part).collect::<Vec<_>>().join(", ");
    match ty {
        Type::Int => "int".into(),
        Type::Byte => "byte".into(),
        Type::Float64 => "float64".into(),
        Type::Float(width) => width.name().into(),
        Type::Bool => "bool".into(),
        Type::String => "string".into(),
        Type::Error => "error".into(),
        Type::Slice(element) => format!("{}[]", part(element)),
        Type::Array(length, element) => format!("{}[{length}]", part(element)),
        Type::Map(key, value) => format!("map[{}, {}]", part(key), part(value)),
        Type::Optional(inner) => format!("?{}", part(inner)),
        Type::Tuple(types) => format!("({})", list(types)),
        // Generic and library types carry generated names; their fields say more.
        Type::Struct(name, fields) if type_exports::internal(name) => format!(
            "struct {{ {} }}",
            fields
                .iter()
                .map(|(field, ty)| format!("{} {field};", part(ty)))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        Type::Struct(name, _) | Type::Enum(name, ..) => name.clone(),
        Type::Reference(ReferenceType::StructInstance(owner)) => part(owner),
        Type::Reference(ReferenceType::Callable { .. }) => "a callable".into(),
        Type::Reference(ReferenceType::Context(_)) => "a context".into(),
        Type::Reference(ReferenceType::VStack(_)) => "a vstack".into(),
        Type::Reference(other) => format!("{other:?}"),
    }
}
// Track direct instance event receivers. Event-aware methods also require
// identities for locals of their owner type; ordinary structs remain values.
fn instance_receivers(body: &[Statement]) -> BTreeSet<String> {
    let mut pending = vec![body];
    let mut names = BTreeSet::new();
    while let Some(body) = pending.pop() {
        for stmt in body {
            match &stmt.what {
                Stmt::InstanceEmit(name, ..) | Stmt::InstanceSubscribe(name, ..) => {
                    names.insert(name.clone());
                }
                Stmt::If(branches, otherwise) => {
                    pending.extend(branches.iter().map(|(_, _, body)| body.as_slice()));
                    pending.push(otherwise);
                }
                Stmt::Range(_, _, b) => pending.push(b),
                Stmt::Loop(init, _, post, b, _) => {
                    pending.push(init);
                    pending.push(post);
                    pending.push(b);
                }
                Stmt::Switch(_, cases, default) => {
                    pending.push(default);
                    for (_, b) in cases {
                        pending.push(b);
                    }
                }
                _ => {}
            }
        }
    }
    names
}
// Only static field paths rooted in a local are eligible for nested identities.
fn static_receiver_path(expr: &Expr) -> Option<String> {
    let mut fields = Vec::new();
    let mut current = expr;
    loop {
        match current {
            Expr::Field(receiver, field) => {
                fields.push(field.as_str());
                current = receiver;
            }
            Expr::Name(root) if !root.contains('.') => {
                let mut path = root.clone();
                for field in fields.into_iter().rev() {
                    path.push('.');
                    path.push_str(field);
                }
                return Some(path);
            }
            _ => return None,
        }
    }
}
// Discover candidate method paths without allocating identities for ordinary
// value methods. Their resolved signatures are checked at local declaration.
fn nested_method_candidates(body: &[Statement]) -> BTreeSet<(String, String)> {
    let mut statements = vec![body];
    let mut expressions: Vec<&Expr> = Vec::new();
    let mut paths = BTreeSet::new();
    while let Some(body) = statements.pop() {
        for stmt in body {
            match &stmt.what {
                Stmt::If(branches, otherwise) => {
                    for (_, condition, body) in branches {
                        expressions.push(condition);
                        statements.push(body);
                    }
                    statements.push(otherwise);
                }
                Stmt::Range(_, e, b) => {
                    expressions.push(e);
                    statements.push(b);
                }
                Stmt::Loop(init, e, post, b, _) => {
                    expressions.push(e);
                    statements.push(init);
                    statements.push(post);
                    statements.push(b);
                }
                Stmt::Switch(e, cases, default) => {
                    expressions.push(e);
                    statements.push(default);
                    for (labels, b) in cases {
                        expressions.extend(labels);
                        statements.push(b);
                    }
                }
                Stmt::Emit(_, args) | Stmt::InstanceEmit(_, _, args) => expressions.extend(args),
                Stmt::Const(_, _, e)
                | Stmt::MultiLet(_, e)
                | Stmt::MultiSet(_, e)
                | Stmt::Defer(e)
                | Stmt::Set(_, e)
                | Stmt::Eval(e) => expressions.push(e),
                Stmt::Let(_, _, Some(e)) | Stmt::Return(Some(e)) => expressions.push(e),
                Stmt::Assign(a, b) => {
                    expressions.push(a);
                    expressions.push(b);
                }
                _ => {}
            }
        }
    }
    while let Some(expr) = expressions.pop() {
        match expr {
            Expr::Method(receiver, method, args) => {
                if let Some(path) = static_receiver_path(receiver) {
                    paths.insert((path, method.clone()));
                }
                expressions.push(receiver);
                expressions.extend(args);
            }
            Expr::Call(_, _, args)
            | Expr::GenericCall(_, _, args)
            | Expr::Tuple(args)
            | Expr::Text(args)
            | Expr::Aggregate(_, args) => expressions.extend(args),
            Expr::Record(_, fields) => expressions.extend(fields.iter().map(|(_, e)| e)),
            Expr::Await(e) | Expr::Unary(_, e) | Expr::Field(e, _) => expressions.push(e),
            Expr::Binary(_, a, b)
            | Expr::Index(a, b)
            | Expr::SliceEnd(a, b)
            | Expr::AppendSpread(a, b) => {
                expressions.push(a);
                expressions.push(b);
            }
            Expr::Choice(c, a, b) => {
                expressions.push(c);
                expressions.push(a);
                expressions.push(b);
            }
            _ => {}
        }
    }
    paths
}
impl Generator<'_, '_> {
    fn instance_group(&self, owner: &Type) -> Option<u64> {
        self.env
            .struct_events
            .iter()
            .position(|group| &group.owner == owner)
            .and_then(|i| u64::try_from(i).ok())
    }
    fn instance_slot_group(&self, slot: u64) -> Option<u64> {
        let Type::Reference(ReferenceType::StructInstance(owner)) =
            self.locals.get(limits::position(slot))?
        else {
            return None;
        };
        self.instance_group(owner.as_ref())
    }
    fn instance_local_type(&self, name: &str, ty: &Type) -> Type {
        if self.instance_group(ty).is_none() {
            return ty.clone();
        }
        let event_method = self.env.functions.values().any(|(_, sig)| {
            matches!(sig.args.first(),
            Some(Type::Reference(ReferenceType::StructInstance(owner))) if owner.as_ref() == ty)
        });
        let imported_method = self.env.allowed.values().filter_map(|path| self.env.libraries.get(path))
            .any(|lib| lib.function_exports.iter().any(|f| f.default && f.name.starts_with("_nexa_method_")
                && matches!(f.signature.args.first(), Some(Type::Reference(ReferenceType::StructInstance(owner))) if owner.as_ref() == ty)));
        if self.instance_names.contains(name) || event_method || imported_method {
            Type::Reference(ReferenceType::StructInstance(Arc::new(ty.clone())))
        } else {
            ty.clone()
        }
    }
    // Only the method's own receiver is passed by identity. Ordinary methods,
    // other arguments and expression reads retain the existing value semantics.
    fn identity_method(&self, owner: &Type, method: &str, ty: &Type) -> bool {
        let Type::Struct(owner, _) = owner else {
            return false;
        };
        let symbol = method_name(owner, method);
        if let Some((_, sig)) = self.env.functions.get(&symbol) {
            return sig.args.first() == Some(ty);
        }
        self.env
            .allowed
            .values()
            .filter_map(|path| self.env.libraries.get(path))
            .any(|lib| {
                lib.default_function_export(&symbol)
                    .is_some_and(|f| f.signature.args.first() == Some(ty))
            })
    }
    fn nested_method_slot(&self, receiver: &Expr) -> Option<(u64, Vec<u64>, u64)> {
        let path = static_receiver_path(receiver)?;
        let (root, fields) = path.split_once('.')?;
        let (root_slot, ty) = self.names.get(root)?;
        let (fields, _) = Self::nested_field_path(ty, fields).ok()?;
        let slot = *self.nested_instances.get(&(*root_slot, fields.clone()))?;
        Some((*root_slot, fields, slot))
    }
    fn instance_method_receiver(&self, receiver: &Expr, method: &str) -> Option<(u64, Type)> {
        let slot = if let Expr::Name(name) = receiver {
            self.names.get(name)?.0
        } else {
            self.nested_method_slot(receiver)?.2
        };
        let ty = self.locals.get(limits::position(slot))?;
        let Type::Reference(ReferenceType::StructInstance(owner)) = ty else {
            return None;
        };
        self.identity_method(owner.as_ref(), method, ty)
            .then(|| (slot, ty.clone()))
    }
    fn instance_op(
        &mut self,
        id: u16,
        group: u64,
        event: Option<u64>,
        handler: Option<Id>,
    ) -> Result<()> {
        let operands = features::encode_instance_operands(group, event, handler);
        self.emit(Op::Feature(id, operands))?;
        Ok(())
    }
    fn nested_field_path(ty: &Type, fields: &str) -> Result<(Vec<u64>, Type)> {
        let mut ty = ty.clone();
        let mut indices = Vec::new();
        for name in fields.split('.') {
            let index = field_index(&ty, name)?;
            ty = ty.field(index)?;
            indices.push(index);
        }
        Ok((indices, ty))
    }
    fn instance_receiver(&self, receiver: &str, event: &str) -> Result<(u64, u64, u64, Vec<Type>)> {
        let slot = if let Some((root, fields)) = receiver.split_once('.') {
            let (root_slot, ty) = self
                .names
                .get(root)
                .ok_or("nested event receiver must have a local variable root")?;
            let (path, _) = Self::nested_field_path(ty, fields)?;
            *self.nested_instances.get(&(*root_slot, path))
                .ok_or("nested event receiver requires a locally declared value struct and an event-bearing field")?
        } else {
            self.names
                .get(receiver)
                .ok_or("instance event receiver must be a local variable")?
                .0
        };
        let group = self
            .instance_slot_group(slot)
            .ok_or("instance event receiver requires a local struct with events")?;
        let (index, declaration) = self.env.struct_events[limits::position(group)]
            .events
            .iter()
            .enumerate()
            .find(|(_, e)| e.name == event)
            .ok_or("unknown struct event")?;
        Ok((
            slot,
            group,
            u64::try_from(index).map_err(|_| "struct event index overflow")?,
            declaration.args.clone(),
        ))
    }
    // Allocate a hidden identity slot for every referenced static field path of
    // this local declaration. The enclosing record keeps its ordinary value type.
    // A reference-backed root may be mutated by another frame; do not pretend
    // that a frame-local shadow can track those writes.
    fn prepare_nested_instances(&mut self, root: u64, name: &str, ty: &Type) -> Result<()> {
        if self.instance_slot_group(root).is_some() {
            return Ok(());
        }
        let paths: Vec<_> = self
            .instance_names
            .iter()
            .map(|receiver| (receiver, None))
            .chain(
                self.nested_method_paths
                    .iter()
                    .map(|(receiver, method)| (receiver, Some(method.as_str()))),
            )
            .filter_map(|(receiver, method)| {
                let (prefix, fields) = receiver.split_once('.')?;
                if prefix != name {
                    return None;
                }
                let (path, owner) = Self::nested_field_path(ty, fields).ok()?;
                self.instance_group(&owner)?;
                if let Some(method) = method {
                    let reference =
                        Type::Reference(ReferenceType::StructInstance(Arc::new(owner.clone())));
                    if !self.identity_method(&owner, method, &reference) {
                        return None;
                    }
                }
                Some((path, owner))
            })
            .collect();
        for (path, owner) in paths {
            if !self.nested_instances.contains_key(&(root, path.clone())) {
                let slot = self.temp(Type::Reference(ReferenceType::StructInstance(Arc::new(
                    owner,
                ))))?;
                self.nested_instances.insert((root, path), slot);
            }
        }
        Ok(())
    }
    // A full/ancestor assignment copies the nested value and replaces its
    // identity. A descendant update keeps the identity and updates its record.
    // Unrelated fields leave both identity and data alone. Index traversals
    // cannot themselves be part of a static record path.
    fn refresh_nested_instances(
        &mut self,
        root: u64,
        changed: &[u64],
        complete: bool,
    ) -> Result<()> {
        let entries: Vec<_> = self
            .nested_instances
            .iter()
            .filter_map(|((slot, path), reference)| {
                if *slot != root {
                    return None;
                }
                let replace = complete && path.starts_with(changed);
                if replace || changed.starts_with(path) {
                    Some((path.clone(), *reference, replace))
                } else {
                    None
                }
            })
            .collect();
        for (path, slot, replace) in entries {
            let group = self
                .instance_slot_group(slot)
                .ok_or("missing nested instance owner")?;
            if !replace {
                self.emit(Op::LoadLocal(slot))?;
            }
            self.emit(Op::LoadLocal(root))?;
            for field in path {
                self.emit(Op::Field(field))?;
            }
            if replace {
                self.instance_op(features::STRUCT_INSTANCE_CREATE, group, None, None)?;
                self.emit(Op::StoreLocal(slot))?;
            } else {
                self.instance_op(features::STRUCT_INSTANCE_WRITE, group, None, None)?;
            }
        }
        Ok(())
    }
    // After an identity-receiver method, rebuild its value path from the latest
    // enclosing record (arguments may have updated sibling fields). The nested
    // reference itself is not replaced. Refresh only tracked ancestors.
    fn write_nested_method_record(&mut self, root: u64, path: &[u64], slot: u64) -> Result<()> {
        let mut ty = self
            .locals
            .get(limits::position(root))
            .ok_or("missing nested root")?
            .clone();
        self.emit(Op::LoadLocal(root))?;
        let mut reverse = Vec::new();
        for (i, field) in path.iter().copied().enumerate() {
            let parent = self.temp(ty.clone())?;
            self.emit(Op::StoreLocal(parent))?;
            let child = ty.field(field)?;
            reverse.push((parent, field, ty));
            ty = child;
            if i + 1 < path.len() {
                self.emit(Op::LoadLocal(parent))?;
                self.emit(Op::Field(field))?;
            }
        }
        let group = self
            .instance_slot_group(slot)
            .ok_or("missing nested method owner")?;
        self.emit(Op::LoadLocal(slot))?;
        self.instance_op(features::STRUCT_INSTANCE_READ, group, None, None)?;
        for (parent, field, parent_ty) in reverse.into_iter().rev() {
            let child = self.temp(ty)?;
            self.emit(Op::StoreLocal(child))?;
            self.emit(Op::LoadLocal(parent))?;
            self.emit(Op::LoadLocal(child))?;
            self.emit(Op::SetField(field))?;
            ty = parent_ty;
        }
        self.emit(Op::StoreLocal(root))?;
        self.refresh_nested_instances(root, &path[..path.len() - 1], false)
    }
    // Drop only compiler-owned identity roots. Ordinary source locals and
    // argument/return types retain their existing representation. The arena's
    // existing trace/journal controls reclamation and pending deliveries.
    fn release_instance_roots(&mut self, roots: Vec<u64>) -> Result<()> {
        let mut slots = BTreeSet::new();
        for root in roots {
            if self.instance_slot_group(root).is_some() {
                slots.insert(root);
            }
            slots.extend(
                self.nested_instances
                    .iter()
                    .filter_map(|((owner, _), slot)| (*owner == root).then_some(*slot)),
            );
        }
        for slot in slots {
            let ty = self
                .locals
                .get(limits::position(slot))
                .ok_or("missing instance local")?
                .clone();
            self.emit(Op::Const(Value::try_zero(ty)?))?;
            self.emit(Op::StoreLocal(slot))?;
        }
        Ok(())
    }
    fn release_instance_scope(&mut self, saved: &BTreeMap<String, (u64, Type)>) -> Result<()> {
        let roots = self
            .names
            .iter()
            .filter_map(|(name, (slot, _))| (!saved.contains_key(name)).then_some(*slot))
            .collect();
        self.release_instance_roots(roots)
    }
    fn release_instance_control(&mut self, floor: usize) -> Result<()> {
        let roots = self
            .names
            .values()
            .filter_map(|(slot, _)| (*slot >= floor as u64).then_some(*slot))
            .collect();
        self.release_instance_roots(roots)
    }
    fn store_local_value(&mut self, slot: u64) -> Result<()> {
        if let Some(group) = self.instance_slot_group(slot) {
            self.instance_op(features::STRUCT_INSTANCE_CREATE, group, None, None)?;
        }
        self.emit(Op::StoreLocal(slot))?;
        self.refresh_nested_instances(slot, &[], true)?;
        Ok(())
    }
    /// Appends instruction `op` (`Op`) to the generated bytecode.
    ///
    /// Returns its zero-based position as `Result<usize>`; rejects the insertion if the
    /// function instruction limit is reached.
    fn emit(&mut self, op: Op) -> Result<usize> {
        features::require_profile_operation(self.env.disabled_features, &op)?;
        let i = self.code.len();
        self.code.push(op);
        Ok(i)
    }
    /// Reports whether `alias::name` is `std::crypto::utils::SecureZeroize`.
    fn is_zeroize_call(&self, alias: &Option<String>, name: &str) -> bool {
        name == "SecureZeroize"
            && alias
                .as_ref()
                .and_then(|a| self.env.allowed.get(a))
                .is_some_and(|path| path == "std/crypto/utils")
    }
    /// Puts the byte slice for `SecureZeroize` on the stack so that the named storage is
    /// wiped, not a copy of it.
    ///
    /// A variable, state field, struct field or element is emptied first. That leaves the
    /// value on the stack as its only holder, which the native function then overwrites.
    /// Temporaries and read-only values are passed on unchanged. Returns `Result<()>`.
    fn zeroize_argument(&mut self, argument: &Expr) -> Result<()> {
        let bytes = Type::Slice(Arc::new(Type::Byte));
        let mut root = argument;
        while let Expr::Field(a, _) | Expr::Index(a, _) = root {
            root = a;
        }
        // Reactive expressions may not write, so they pass a copy like any other call.
        let writable = !self.pure
            && matches!(root, Expr::Name(n) if self.names.contains_key(n)
                || (self.env.states.contains_key(n) && !self.env.readonly.contains(n)));
        if !writable {
            return require(self.expr(argument)?, bytes);
        }
        let names = self.names.clone();
        let mut place = argument.clone();
        self.pin_indices(&mut place)?;
        require(self.expr(&place)?, bytes.clone())?;
        let empty = Value::try_zero(bytes)?;
        if let Expr::Name(n) = &place {
            let local = self.names.get(n).map(|(slot, _)| *slot);
            let state = self.env.states.get(n).map(|(slot, _)| *slot);
            self.emit(Op::Const(empty))?;
            if let Some(slot) = local {
                self.store_local_value(slot)?;
            } else {
                self.emit(Op::StoreState(state.ok_or("unknown variable")?))?;
            }
        } else {
            self.assign(&place, &Expr::Val(empty))?;
        }
        self.names = names;
        Ok(())
    }
    /// Evaluates computed indices of `place` once into temporaries, so that the place can
    /// be read and then written. Returns `Result<()>`.
    fn pin_indices(&mut self, place: &mut Expr) -> Result<()> {
        match place {
            Expr::Field(a, _) => self.pin_indices(a),
            Expr::Index(a, key) => {
                self.pin_indices(a)?;
                if !matches!(key.as_ref(), Expr::Name(_) | Expr::Val(_)) {
                    let ty = self.expr(key)?.ok_or("void index")?;
                    let slot = self.temp(ty.clone())?;
                    self.emit(Op::StoreLocal(slot))?;
                    // A space cannot appear in a source identifier.
                    let name = format!("index {slot}");
                    self.names.insert(name.clone(), (slot, ty));
                    **key = Expr::Name(name);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    /// Clears a compiler temporary that could keep byte data alive, which would stop
    /// `SecureZeroize` from overwriting it. Returns `Result<()>`.
    fn release_temp(&mut self, slot: u64, ty: &Type) -> Result<()> {
        if !holds_byte_slice(ty) {
            return Ok(());
        }
        if let Ok(zero) = Value::try_zero(ty.clone()) {
            self.emit(Op::Const(zero))?;
            self.emit(Op::StoreLocal(slot))?;
        }
        Ok(())
    }
    /// Registers the concrete native signature in the regular import table.
    /** `LoadLib(path)`, `ResolveFromLib(library, ALIAS)` and calls of a `#dynlib` alias.
    Returns `None` if `name` is none of them, else the call's result type. **/
    fn dynlib_call(
        &mut self,
        name: &str,
        args: &[Expr],
        awaited: bool,
        deferred: bool,
    ) -> Result<Option<Option<Type>>> {
        use Op::*;
        let function = self.env.dynlib_functions.get(name).cloned();
        if name != "LoadLib" && name != "ResolveFromLib" && function.is_none() {
            return Ok(None);
        }
        if self.pure || awaited || deferred {
            return Err(format!(
                "{name} is called directly, not in a view, with await or defer"
            ));
        }
        features::require_compiler_feature(self.env.disabled_features, "dynlibs")?;
        if let Some(function) = function {
            let (slot, _) = self
                .env
                .states
                .get(&dynlib_state(name))
                .cloned()
                .ok_or("missing #dynlib state")?;
            if args.len() != function.signature.args.len() {
                return Err(format!("argument count for {name}"));
            }
            self.emit(LoadState(slot))?;
            self.emit(Unwrap)?;
            // The arguments were left out of the replay: they follow the function.
            let pending = self.replay.take();
            let mut compiled = Ok(());
            for (e, t) in args.iter().zip(&function.signature.args) {
                compiled = self.expr(e).and_then(|ty| require(ty, t.clone()));
                if compiled.is_err() {
                    break;
                }
            }
            self.replay = pending;
            compiled?;
            self.emit(CallIndirect)?;
            return Ok(Some(function.signature.result.clone()));
        }
        let (id, sig) = stdlib::named("core/dynlib", name).ok_or("missing core/dynlib")?;
        if name == "LoadLib" {
            let [path] = args else {
                return Err("LoadLib takes one path".into());
            };
            require(self.expr(path)?, Type::String)?;
        } else {
            let [library, Expr::Name(alias)] = args else {
                return Err("ResolveFromLib takes a library and a #dynlib alias".into());
            };
            let function = self
                .env
                .dynlib_functions
                .get(alias)
                .cloned()
                .ok_or_else(|| format!("{alias} is no #dynlib alias"))?;
            let (slot, _) = self
                .env
                .states
                .get(&dynlib_state(alias))
                .cloned()
                .ok_or("missing #dynlib state")?;
            require(self.expr(library)?, Type::String)?;
            let (major, minor) = match function.version {
                None => (-1, -1),
                Some(v) => (
                    i64::try_from(v.major).map_err(|_| "version out of range")?,
                    i64::try_from(v.minor).map_err(|_| "version out of range")?,
                ),
            };
            self.emit(Const(Value::text(&function.name)?))?;
            self.emit(Const(Value::Int(major)))?;
            self.emit(Const(Value::Int(minor)))?;
            self.emit(Const(Value::Int(
                i64::try_from(slot).map_err(|_| "too many states")?,
            )))?;
        }
        self.standard_import("core/dynlib", name, id, &sig, None)?;
        Ok(Some(sig.result))
    }

    fn standard_import(
        &mut self,
        path: &str,
        name: &str,
        target: Id,
        sig: &Signature,
        ty: Option<&Type>,
    ) -> Result<()> {
        if path == "std/fs" {
            features::require_compiler_feature(self.env.disabled_features, "fs")?;
            if self.pure {
                return Err("filesystem calls not allowed in reactive expressions".into());
            }
        }
        let key = ty
            .map(|t| binary::type_key(std::slice::from_ref(t)))
            .unwrap_or_default();
        let import = Import {
            id: Id::symbol(&format!("stdlib-import:{path}:{name}"), &key),
            target,
            asynchronous: false,
            alias: path.into(),
            symbol: name.into(),
            symbol_version: None,
            signature: sig.clone(),
        };
        if !self.env.imports.contains(&import) {
            self.env.imports.push(import.clone());
        }
        self.emit(Op::CallImport(import.id))?;
        Ok(())
    }
    /// Replaces the destination of the branch at instruction index `i` (`usize`) with the
    /// current end of the instruction stream.
    ///
    /// Returns `Result<()>`; rejects destinations outside the `u64` range and instructions
    /// other than `Jump` or `JumpFalse`. Panics if `i` is not a valid instruction index;
    /// callers must retain indices returned by `emit`.
    fn patch(&mut self, i: usize) -> Result<()> {
        // Resolve forward branches only after their destination has been emitted.
        let target = u64::try_from(self.code.len()).map_err(|_| "jump range")?;
        self.code[i] = match self.code[i] {
            Op::Jump(_) => Op::Jump(target),
            Op::JumpFalse(_) => Op::JumpFalse(target),
            _ => return Err("internal branch patch".into()),
        };
        Ok(())
    }
    /// Compiles expression `e` (`&Expr`) into bytecode and returns `Result<Option<Type>>`,
    /// where `None` denotes a void expression. Validates operands, names, call signatures,
    /// aggregate operations and reactive-expression restrictions. May append instructions and
    /// update temporary locals or import metadata before reporting an error; compilation aborts
    /// rather than rolling back partial emission.
    fn expr(&mut self, e: &Expr) -> Result<Option<Type>> {
        // The direct emitter still calls `expr` for child operands. In replay
        // mode these child expressions have already been compiled iteratively.
        if let Some(replay) = &mut self.replay {
            return replay
                .next()
                .ok_or_else(|| "internal expression replay underflow".into());
        }
        enum Work<'a> {
            Visit(&'a Expr),
            VisitCoerced(&'a Expr, Type),
            Finish(&'a Expr, usize),
            EndComputed(bool),
            ChoiceCondition(&'a Expr, &'a Expr),
            ChoiceThen(&'a Expr, usize),
            ChoiceElse(usize),
            LogicalLeft(&'a Expr, bool),
            LogicalRight(usize, bool),
            TextPart(&'a [Expr], usize),
            TextContinue(&'a [Expr], usize),
        }
        let computed = self.env.computed;
        let mut work = vec![Work::Visit(e)];
        let mut values: Vec<Option<Type>> = Vec::new();
        while let Some(step) = work.pop() {
            match step {
                Work::VisitCoerced(e, expected) => {
                    if let Some(value) = direct_float_literal(e, &expected) {
                        self.emit(Op::Const(value?))?;
                        values.push(Some(expected));
                        continue;
                    }
                    if let Expr::Val(Value::Int(v)) = e {
                        if matches!(&expected, Type::Byte | Type::Float64 | Type::Float(_)) {
                            let v = data_ops::convert(Value::Int(*v), &expected)?;
                            self.emit(Op::Const(v))?;
                            values.push(Some(expected.clone()));
                            continue;
                        }
                    }
                    work.push(Work::Visit(e));
                }
                Work::Visit(e) => match e {
                    Expr::Name(n)
                        if self
                            .constants
                            .get(n)
                            .or_else(|| self.env.constants.get(n))
                            .is_none()
                            && self
                                .names
                                .get(n)
                                .filter(|_| !self.pure || self.expanding.is_empty())
                                .is_none()
                            && !self.env.states.contains_key(n)
                            && computed.contains_key(n) =>
                    {
                        if self.expanding.contains(n) {
                            return Err("computed cycle".into());
                        }
                        let old = self.pure;
                        self.pure = true;
                        self.expanding.push(n.clone());
                        work.push(Work::EndComputed(old));
                        work.push(Work::Visit(computed.get(n).ok_or("computed not found")?));
                    }
                    Expr::Choice(condition, then, other) => {
                        work.push(Work::ChoiceCondition(then, other));
                        work.push(Work::Visit(condition));
                    }
                    Expr::Binary(op, left, right) if *op == "&&" || *op == "||" => {
                        work.push(Work::LogicalLeft(right, *op == "||"));
                        work.push(Work::Visit(left));
                    }
                    Expr::Tuple(es) => {
                        work.push(Work::Finish(e, es.len()));
                        work.extend(es.iter().rev().map(Work::Visit));
                    }
                    Expr::Text(parts) => work.push(Work::TextPart(parts, 0)),
                    Expr::GenericCall(_, _, args) => {
                        work.push(Work::Finish(e, args.len()));
                        work.extend(args.iter().rev().map(Work::Visit));
                    }
                    Expr::Call(None, name, args)
                        if args.len() == 1
                            && numeric_type(name)
                                .is_some_and(|t| is_direct_float_literal(&args[0], &t)) =>
                    {
                        let t = numeric_type(name).unwrap();
                        self.emit(Op::Const(direct_float_literal(&args[0], &t).unwrap()?))?;
                        values.push(Some(t));
                    }
                    Expr::Call(alias, name, args) => {
                        // `alias::name()` always refers to an import, even when a value
                        // has the same name; methods on values are written `value.name()`.
                        // A #dynlib function compiles its arguments after the function.
                        let skip = if alias.is_none()
                            && (static_system_call(name)
                                || self.env.dynlib_functions.contains_key(name))
                        {
                            args.len()
                        } else {
                            usize::from(
                                alias.is_none()
                                    && !args.is_empty()
                                    && (name == "cancelTask"
                                        || name == "scheduleTimer"
                                        || name == "cancelTimer"),
                            )
                        };
                        // `SecureZeroize` compiles its own argument, to reach the variable.
                        if self.is_zeroize_call(alias, name) {
                            work.push(Work::Finish(e, 0));
                            continue;
                        }
                        // The alias given to ResolveFromLib is no value.
                        let tail = usize::from(
                            alias.is_none() && name == "ResolveFromLib" && args.len() == 2,
                        );
                        let n = args.len().saturating_sub(skip + tail);
                        let constructor = if (alias.is_none() && static_system_call(name))
                            || matches!(
                                name.as_str(),
                                "cancelTask" | "scheduleTimer" | "cancelTimer"
                            ) {
                            None
                        } else if let Some(alias) = alias {
                            if self
                                .env
                                .allowed
                                .get(alias)
                                .is_some_and(|path| stdlib::reserved_path(path))
                            {
                                None
                            } else {
                                self.env.types.get(&format!("{alias}.{name}"))
                            }
                        } else if numeric_type(name).is_some() {
                            None
                        } else {
                            self.env.types.get(name)
                        };
                        let expected = constructor
                            .filter(|t| interface_variants(t).is_none())
                            .map(|t| aggregate_expected(t, args.len()));
                        work.push(Work::Finish(e, n));
                        for (i, arg) in args
                            .iter()
                            .enumerate()
                            .take(args.len() - tail)
                            .skip(skip)
                            .rev()
                        {
                            if let Some(t) =
                                expected.as_ref().and_then(|ts| ts.get(i)).and_then(|t| *t)
                            {
                                if (matches!(arg, Expr::Val(Value::Int(_)))
                                    && matches!(t, Type::Byte | Type::Float64 | Type::Float(_)))
                                    || is_direct_float_literal(arg, t)
                                {
                                    work.push(Work::VisitCoerced(arg, (*t).clone()));
                                    continue;
                                }
                            }
                            work.push(Work::Visit(arg));
                        }
                    }
                    Expr::Method(receiver, method, args) => {
                        work.push(Work::Finish(e, args.len() + 1));
                        work.extend(args.iter().rev().map(Work::Visit));
                        if let Some((slot, ty)) = self.instance_method_receiver(receiver, method) {
                            self.emit(Op::LoadLocal(slot))?;
                            values.push(Some(ty));
                        } else {
                            work.push(Work::Visit(receiver));
                        }
                    }
                    Expr::Await(inner) => match inner.as_ref() {
                        Expr::Call(_, _, args) => {
                            work.push(Work::Finish(e, args.len()));
                            work.extend(args.iter().rev().map(Work::Visit));
                        }
                        Expr::Method(receiver, method, args) => {
                            work.push(Work::Finish(e, args.len() + 1));
                            work.extend(args.iter().rev().map(Work::Visit));
                            if let Some((slot, ty)) =
                                self.instance_method_receiver(receiver, method)
                            {
                                self.emit(Op::LoadLocal(slot))?;
                                values.push(Some(ty));
                            } else {
                                work.push(Work::Visit(receiver));
                            }
                        }
                        _ => return Err("await requires a function call".into()),
                    },
                    Expr::Aggregate(t, args) => {
                        let resolved = resolve_type(t, self.env.types, &mut vec![])?;
                        let expected = aggregate_expected(&resolved, args.len());
                        work.push(Work::Finish(e, args.len()));
                        for (i, arg) in args.iter().enumerate().rev() {
                            if let Some(t) = expected.get(i).and_then(|t| *t) {
                                if (matches!(arg, Expr::Val(Value::Int(_)))
                                    && matches!(t, Type::Byte | Type::Float64 | Type::Float(_)))
                                    || is_direct_float_literal(arg, t)
                                {
                                    work.push(Work::VisitCoerced(arg, (*t).clone()));
                                    continue;
                                }
                            }
                            work.push(Work::Visit(arg));
                        }
                    }
                    Expr::Record(ty, fields) => {
                        let t = record_type(ty, self.env.types)?;
                        let ordered = ordered_field_refs(&t, fields)?;
                        let expected = aggregate_expected(&t, ordered.len());
                        work.push(Work::Finish(e, ordered.len()));
                        for (i, arg) in ordered.into_iter().enumerate().rev() {
                            if let Some(t) = expected.get(i).and_then(|t| *t) {
                                if (matches!(arg, Expr::Val(Value::Int(_)))
                                    && matches!(t, Type::Byte | Type::Float64 | Type::Float(_)))
                                    || is_direct_float_literal(arg, t)
                                {
                                    work.push(Work::VisitCoerced(arg, (*t).clone()));
                                    continue;
                                }
                            }
                            work.push(Work::Visit(arg));
                        }
                    }
                    Expr::Field(child, _) | Expr::Unary(_, child) => {
                        work.push(Work::Finish(e, 1));
                        work.push(Work::Visit(child));
                    }
                    Expr::Index(a, b)
                    | Expr::SliceEnd(a, b)
                    | Expr::AppendSpread(a, b)
                    | Expr::Binary(_, a, b) => {
                        work.push(Work::Finish(e, 2));
                        work.push(Work::Visit(b));
                        work.push(Work::Visit(a));
                    }
                    _ => work.push(Work::Finish(e, 0)),
                },
                Work::Finish(e, children) => {
                    let start = values
                        .len()
                        .checked_sub(children)
                        .ok_or("internal expression type stack")?;
                    let replay = values.split_off(start);
                    self.replay = Some(replay.into_iter());
                    let result = self.expr_direct(e);
                    let pending = self
                        .replay
                        .take()
                        .ok_or("internal expression replay state")?;
                    let result = result?;
                    if pending.len() != 0 {
                        return Err("internal expression replay mismatch".into());
                    }
                    values.push(result);
                }
                Work::EndComputed(old) => {
                    self.expanding.pop();
                    self.pure = old;
                }
                Work::TextPart(parts, i) => {
                    if i == parts.len() {
                        values.push(Some(Type::String));
                    } else {
                        work.push(Work::TextContinue(parts, i));
                        work.push(Work::Visit(&parts[i]));
                    }
                }
                Work::TextContinue(parts, i) => {
                    let ty = values
                        .pop()
                        .ok_or("text fragment type stack")?
                        .ok_or("void text fragment")?;
                    if ty != Type::String {
                        if !ty.scalar() {
                            return Err("text interpolation requires scalar".into());
                        }
                        self.emit(Op::ToText)?;
                    }
                    if i > 0 {
                        self.emit(Op::Concat)?;
                    }
                    work.push(Work::TextPart(parts, i + 1));
                }
                Work::ChoiceCondition(then, other) => {
                    require(values.pop().ok_or("condition type stack")?, Type::Bool)?;
                    let jump_false = self.emit(Op::JumpFalse(0))?;
                    work.push(Work::ChoiceThen(other, jump_false));
                    work.push(Work::Visit(then));
                }
                Work::ChoiceThen(other, jump_false) => {
                    require(values.pop().ok_or("choice type stack")?, Type::String)?;
                    let end = self.emit(Op::Jump(0))?;
                    self.patch(jump_false)?;
                    work.push(Work::ChoiceElse(end));
                    work.push(Work::Visit(other));
                }
                Work::ChoiceElse(end) => {
                    require(values.pop().ok_or("choice type stack")?, Type::String)?;
                    self.patch(end)?;
                    values.push(Some(Type::String));
                }
                Work::LogicalLeft(rhs, is_or) => {
                    require(values.pop().ok_or("logical type stack")?, Type::Bool)?;
                    if is_or {
                        self.emit(Op::Not)?;
                    }
                    let skip = self.emit(Op::JumpFalse(0))?;
                    work.push(Work::LogicalRight(skip, is_or));
                    work.push(Work::Visit(rhs));
                }
                Work::LogicalRight(skip, is_or) => {
                    require(values.pop().ok_or("logical type stack")?, Type::Bool)?;
                    let end = self.emit(Op::Jump(0))?;
                    self.patch(skip)?;
                    self.emit(Op::Const(Value::Bool(is_or)))?;
                    self.patch(end)?;
                    values.push(Some(Type::Bool));
                }
            }
        }
        if values.len() != 1 {
            return Err("internal expression result stack".into());
        }
        values
            .pop()
            .ok_or_else(|| "internal expression result stack".into())
    }

    /// Emits one node using child types already supplied by the iterative driver.
    fn expr_direct(&mut self, e: &Expr) -> Result<Option<Type>> {
        use Op::*;
        let t = match e {
            Expr::Tuple(es) => {
                let mut ts = vec![];
                for e in es {
                    ts.push(self.expr(e)?.ok_or("void tuple member")?);
                }
                let t = Type::Tuple(ts.into());
                t.validate()?;
                self.emit(Make(
                    t.clone(),
                    u64::try_from(es.len()).map_err(|_| "constructor operand count overflow")?,
                ))?;
                t
            }
            Expr::Val(v) => {
                self.emit(Const(v.clone()))?;
                v.ty()
            }
            Expr::FloatLiteral(text) => {
                self.emit(Const(Value::float(
                    text.parse().map_err(|_| "invalid float64")?,
                )?))?;
                Type::Float64
            }
            Expr::Choice(cond, a, b) => {
                require(self.expr(cond)?, Type::Bool)?;
                let jf = self.emit(JumpFalse(0))?;
                require(self.expr(a)?, Type::String)?;
                let end = self.emit(Jump(0))?;
                self.patch(jf)?;
                require(self.expr(b)?, Type::String)?;
                self.patch(end)?;
                Type::String
            }
            Expr::Text(parts) => {
                for (i, part) in parts.iter().enumerate() {
                    let ty = self.expr(part)?.ok_or("void text fragment")?;
                    if ty != Type::String {
                        if !ty.scalar() {
                            return Err("text interpolation requires scalar".into());
                        }
                        self.emit(ToText)?;
                    }
                    if i > 0 {
                        self.emit(Concat)?;
                    }
                }
                Type::String
            }
            Expr::Name(n) => {
                if let Some(v) = self
                    .constants
                    .get(n)
                    .or_else(|| self.env.constants.get(n))
                    .cloned()
                {
                    self.emit(Const(v.clone()))?;
                    v.ty()
                } else if let Some(v) = enum_member(self.env.types, n) {
                    let ty = v.ty();
                    self.emit(Const(v))?;
                    ty
                } else if let Some((i, t)) = self
                    .names
                    .get(n)
                    .cloned()
                    .filter(|_| !self.pure || self.expanding.is_empty())
                {
                    self.emit(LoadLocal(i))?;
                    if let Some(group) = self.instance_slot_group(i) {
                        self.instance_op(features::STRUCT_INSTANCE_READ, group, None, None)?;
                    }
                    t
                } else if let Some((i, t)) = self.env.states.get(n).cloned() {
                    self.emit(LoadState(i))?;
                    t
                } else if self.env.computed.contains_key(n) {
                    // Computed values are expanded by the iterative driver before
                    // reaching the direct per-node emitter.
                    return Err("internal computed expansion dispatch".into());
                } else {
                    return Err(format!("unknown variable {n}"));
                }
            }
            Expr::GenericCall(name, types, args) => {
                let (alias, member) = name.split_once('.').ok_or("unresolved generic call")?;
                if self.names.contains_key(alias)
                    || self.constants.contains_key(alias)
                    || self.env.constants.contains_key(alias)
                    || self.env.states.contains_key(alias)
                {
                    return Err("standard import shadowed".into());
                }
                let path = self
                    .env
                    .allowed
                    .get(alias)
                    .ok_or("undeclared standard import")?
                    .clone();
                let id = stdlib::typed_named(&path, member).ok_or("unresolved generic call")?;
                if types.len() != 1 || args.len() != 1 {
                    return Err("typed standard call requires one type and one argument".into());
                }
                let ty = types[0].clone();
                let sig = stdlib::typed_signature(id, &ty)?;
                require(self.expr(&args[0])?, sig.args[0].clone())?;
                self.standard_import(&path, member, id, &sig, Some(&ty))?;
                return Ok(sig.result);
            }
            Expr::Method(receiver, name, args) => {
                return self.method_call(receiver, name, args, false, false)
            }
            Expr::Call(alias, name, args) => {
                return self.call_expr(alias, name, args, false, false)
            }
            Expr::Await(e) => {
                return match e.as_ref() {
                    Expr::Call(alias, name, args) => self.call_expr(alias, name, args, true, false),
                    Expr::Method(receiver, name, args) => {
                        self.method_call(receiver, name, args, true, false)
                    }
                    _ => Err("await requires a function call".into()),
                };
            }
            Expr::Aggregate(t, args) => {
                let t = resolve_type(t, self.env.types, &mut vec![])?;
                self.aggregate(t, args)?
            }
            Expr::None(t) => {
                let t = Type::Optional(Arc::new(resolve_type(t, self.env.types, &mut vec![])?));
                self.aggregate(t, &[])?
            }
            Expr::Record(ty, fields) => {
                let t = record_type(ty, self.env.types)?;
                let args = ordered_field_refs(&t, fields)?;
                self.aggregate_refs(t, &args)?
            }
            Expr::Field(a, n) => {
                let t = self.expr(a)?.ok_or("void field receiver")?;
                let i = field_index(&t, n)?;
                self.emit(Field(i))?;
                t.field(i)?
            }
            Expr::Index(a, k) => {
                let mut ts = vec![
                    self.expr(a)?.ok_or("void aggregate operand")?,
                    self.expr(k)?.ok_or("void aggregate operand")?,
                ];
                if !data_ops::check(&Index, &mut ts)? || ts.len() != 1 {
                    return Err("aggregate argument count".into());
                }
                self.emit(Index)?;
                ts.pop().unwrap()
            }
            Expr::SliceEnd(a, start) => {
                let source = self.expr(a)?.ok_or("void slice receiver")?;
                require(self.expr(start)?, Type::Int)?;
                let result = Type::Slice(Arc::new(source.element()?));
                self.slice_helper(false, source, result.clone())?;
                result
            }
            Expr::AppendSpread(a, b) => {
                let dest = self.expr(a)?.ok_or("void append destination")?;
                let source = self.expr(b)?.ok_or("void append source")?;
                if !matches!(&dest, Type::Slice(_)) || dest != source {
                    return Err("append spread requires slices of the same type".into());
                }
                self.slice_helper(true, dest.clone(), dest.clone())?;
                dest
            }
            Expr::Unary(op, e) if *op == "++" || *op == "--" => {
                let t = self.expr(e)?.ok_or("void operand")?;
                if !data_ops::numeric(&t) {
                    return Err("numeric operand required".into());
                }
                self.emit(Const(data_ops::convert(Value::Int(1), &t)?))?;
                self.emit(if *op == "++" {
                    Add(t.clone())
                } else {
                    Sub(t.clone())
                })?;
                t
            }
            Expr::Unary(op, e) => {
                let t = self.expr(e)?.ok_or("void operand")?;
                if (*op == "-" && !matches!(t, Type::Int | Type::Float64 | Type::Float(_)))
                    || (*op == "!" && t != Type::Bool)
                {
                    return Err("invalid unary operand".into());
                }
                self.emit(if *op == "-" { Neg(t.clone()) } else { Not })?;
                t
            }
            Expr::Binary(op, a, b) => {
                if *op == "&&" || *op == "||" {
                    require(self.expr(a)?, Type::Bool)?;
                    if *op == "||" {
                        self.emit(Not)?;
                    }
                    let skip = self.emit(JumpFalse(0))?;
                    require(self.expr(b)?, Type::Bool)?;
                    let end = self.emit(Jump(0))?;
                    self.patch(skip)?;
                    self.emit(Const(Value::Bool(*op == "||")))?;
                    self.patch(end)?;
                    Type::Bool
                } else if *op == "==" || *op == "!=" {
                    let t = self.expr(a)?.ok_or("void operand")?;
                    require(self.expr(b)?, t.clone())?;
                    self.emit(Eq(t))?;
                    if *op == "!=" {
                        self.emit(Not)?;
                    }
                    Type::Bool
                } else {
                    let reversed = *op == ">" || *op == ">=";
                    // Preserve evaluation order: a > b == !(a <= b).
                    let t = self.expr(a)?.ok_or("void operand")?;
                    if !data_ops::numeric(&t) {
                        return Err("numeric operand required".into());
                    }
                    require(self.expr(b)?, t.clone())?;
                    let opcode = match *op {
                        "+" => Add(t.clone()),
                        "-" => Sub(t.clone()),
                        "*" => Mul(t.clone()),
                        "/" => Div(t.clone()),
                        "%" => Rem(t.clone()),
                        "<" | ">=" => Lt(t.clone()),
                        "<=" | ">" => Le(t.clone()),
                        _ => return Err("unknown operator".into()),
                    };
                    let result_type = if matches!(&opcode, Lt(_) | Le(_)) {
                        Type::Bool
                    } else {
                        t
                    };
                    self.emit(opcode)?;
                    if reversed {
                        self.emit(Not)?;
                    }
                    result_type
                }
            }
        };
        Ok(Some(t))
    }
    /// Resolves and emits a call to `name` (`&String`) with optional qualifier `alias`
    /// (`&Option<String>`) and operands `args` (`&[Expr]`). `awaited` and `deferred` (`bool`)
    /// select the call mode.
    ///
    /// Returns `Result<Option<Type>>` with the result type, or `None` for void. Validates
    /// local, imported, host and built-in calls, argument types, asynchronous and reactive
    /// restrictions; may emit instructions and register imports or host metadata before an
    /// error.
    fn call_expr(
        &mut self,
        alias: &Option<String>,
        name: &String,
        args: &[Expr],
        awaited: bool,
        deferred: bool,
    ) -> Result<Option<Type>> {
        use Op::*;
        if let Some(a) = alias {
            if !self.env.allowed.contains_key(a) {
                return Err(format!("unknown module {a}"));
            }
        }
        if alias.is_none() {
            if let Some(result) = self.dynlib_call(name, args, awaited, deferred)? {
                return Ok(result);
            }
        }
        if alias.is_none() && matches!(name.as_str(), "HasChunk" | "ReadChunk") {
            if self.pure || awaited || deferred {
                return Err(format!(
                    "{name} is called directly, not in a view, with await or defer"
                ));
            }
            let [id] = args else {
                return Err(format!("{name} takes one chunk id"));
            };
            require(self.expr(id)?, Type::Int)?;
            let read = name == "ReadChunk";
            self.emit(if read { ReadChunk } else { HasChunk })?;
            return Ok(nexa::binary::dynamic_section::signature(read).result);
        }
        if alias.is_none() && static_system_call(name) {
            if self.pure || awaited || deferred {
                return Err("invalid system instruction context".into());
            }
            let number = |expr: &Expr| -> Result<u16> {
                if let Expr::Val(Value::Int(n)) = expr {
                    u16::try_from(*n).map_err(|_| "system operand out of range".into())
                } else {
                    Err("system operand must be an integer literal".into())
                }
            };
            match (name.as_str(), args) {
                ("nsi_fn_available", [Expr::Name(alias)]) => {
                    let contract = self
                        .local_nsi_functions
                        .get(alias)
                        .or_else(|| self.env.nsi_functions.get(alias))
                        .ok_or("unknown NSI function alias")?;
                    self.emit(Feature(
                        features::NSI_AVAILABLE,
                        binary::encode_nsi_contract(contract)?,
                    ))?;
                    return Ok(Some(Type::Bool));
                }
                ("vm_feature_available", operands) => {
                    use features::CapabilityQuery;
                    let query = match operands {
                        [Expr::Name(name)] if features::datatype(name) => {
                            CapabilityQuery::Named(name)
                        }
                        [Expr::Val(Value::String(name))]
                            if features::capability(name).is_some() =>
                        {
                            CapabilityQuery::Named(name)
                        }
                        [Expr::Val(Value::String(path))] => CapabilityQuery::Module(path),
                        [Expr::Val(Value::String(path)), Expr::Val(Value::String(function))] => {
                            CapabilityQuery::Function(path, function)
                        }
                        _ => return Err(
                            "expected a static datatype, capability, module or module and function"
                                .into(),
                        ),
                    };
                    self.emit(Feature(features::VM_FEATURE_AVAILABLE, query.encode()?))?;
                    return Ok(Some(Type::Bool));
                }
                ("featureAvailable", [id]) => {
                    self.emit(Feature(features::QUERY, number(id)?.to_le_bytes().to_vec()))?;
                    return Ok(Some(Type::Bool));
                }
                ("feature", [id, Expr::Val(Value::String(hex))]) => {
                    let id = number(id)?;
                    if id == features::QUERY
                        || hex.len() % 2 != 0
                        || !hex.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return Err("invalid feature ID or hexadecimal operands".into());
                    }
                    let operands = (0..hex.len())
                        .step_by(2)
                        .map(|i| {
                            u8::from_str_radix(&hex[i..i + 2], 16)
                                .map_err(|_| "invalid feature operand".to_owned())
                        })
                        .collect::<Result<Vec<_>>>()?;
                    self.emit(Feature(id, operands))?;
                    return Ok(None);
                }
                ("restrictOpcode" | "restrictFeature", [id, Expr::Name(mode)]) => {
                    let mode = match mode.as_str() {
                        "TRAP" => RestrictionMode::Trap,
                        "SKIP" => RestrictionMode::Skip,
                        _ => return Err("expected TRAP or SKIP".into()),
                    };
                    let id = number(id)?;
                    let target = if name == "restrictOpcode" {
                        let tag = u8::try_from(id).map_err(|_| "opcode tag out of range")?;
                        if !binary::is_opcode_tag(tag) {
                            return Err("unknown opcode restriction target".into());
                        }
                        RestrictionTarget::Opcode(tag)
                    } else {
                        RestrictionTarget::Feature(id)
                    };
                    self.emit(RestrictOpcode(target, mode))?;
                    return Ok(None);
                }
                ("subscribeNSI", [Expr::Name(event), Expr::Name(handler)]) => {
                    let contract = self
                        .local_nsi_events
                        .get(event)
                        .or_else(|| self.env.nsi_events.get(event))
                        .ok_or("unknown NSI event alias")?
                        .clone();
                    let (handler, sig) = self
                        .env
                        .functions
                        .get(handler)
                        .ok_or("unknown system event handler")?;
                    if sig.args != contract.args || sig.result.is_some() {
                        return Err("invalid NSI handler signature".into());
                    }
                    self.emit(SubscribeNSI(contract, *handler))?;
                    return Ok(Some(Type::Reference(ReferenceType::NsiSubscription)));
                }
                ("subscribeHost", [Expr::Name(qualified), Expr::Name(handler)]) => {
                    let (alias, event) = qualified
                        .split_once('.')
                        .ok_or("expected module-qualified host event")?;
                    let path = self
                        .env
                        .allowed
                        .get(alias)
                        .ok_or("undeclared host import")?;
                    let contract = self
                        .env
                        .registry
                        .named_host_event(path, event)
                        .ok_or("unknown host event")?
                        .clone();
                    let (handler, sig) = self
                        .env
                        .functions
                        .get(handler)
                        .ok_or("unknown system event handler")?;
                    if sig.args != contract.args || sig.result.is_some() {
                        return Err("invalid host handler signature".into());
                    }
                    self.emit(SubscribeHost(contract, *handler))?;
                    return Ok(Some(Type::Reference(ReferenceType::HostSubscription)));
                }
                _ => return Err("invalid system instruction operands".into()),
            }
        }
        if alias.is_none()
            && !awaited
            && !deferred
            && matches!(name.as_str(), "unsubscribeNSI" | "unsubscribeHost")
        {
            if self.pure || args.len() != 1 {
                return Err("invalid unsubscribe operands".into());
            }
            let nsi = name == "unsubscribeNSI";
            require(
                self.expr(&args[0])?,
                Type::Reference(if nsi {
                    ReferenceType::NsiSubscription
                } else {
                    ReferenceType::HostSubscription
                }),
            )?;
            self.emit(if nsi { UnsubscribeNSI } else { UnsubscribeHost })?;
            return Ok(None);
        }
        if alias.is_none() {
            if let Some(contract) = self
                .local_nsi_functions
                .get(name)
                .or_else(|| self.env.nsi_functions.get(name))
                .cloned()
            {
                if self.pure
                    || deferred
                    || awaited != contract.asynchronous
                    || (awaited && !self.asynchronous)
                {
                    return Err("invalid NSI call context or async mode".into());
                }
                if args.len() != contract.signature.args.len() {
                    return Err("NSI argument count".into());
                }
                for (e, t) in args.iter().zip(&contract.signature.args) {
                    require(self.expr(e)?, t.clone())?;
                }
                let result = contract.signature.result.clone();
                self.emit(if awaited {
                    AwaitNSI(contract)
                } else {
                    CallNSI(contract)
                })?;
                return Ok(result);
            }
        }
        if alias.is_none() && !awaited && !deferred && name == "cancelTask" {
            if self.pure || args.len() != 1 {
                return Err("cancelTask requires one local async callback".into());
            }
            let Expr::Name(handler) = &args[0] else {
                return Err("cancelTask requires a local callback name".into());
            };
            let (id, _) = self
                .env
                .functions
                .get(handler)
                .cloned()
                .ok_or("unknown task callback")?;
            if !self.env.async_ids.contains(&id) {
                return Err("cancelTask callback must be async".into());
            }
            self.emit(CancelTask(id))?;
            return Ok(None);
        }
        if alias.is_none()
            && !awaited
            && !deferred
            && (name == "scheduleTimer" || name == "cancelTimer")
        {
            if self.pure {
                return Err("timer operation not allowed in reactive expression".into());
            }
            let start = name == "scheduleTimer";
            if args.len() != (if start { 3 } else { 1 }) {
                return Err("timer argument count".into());
            }
            let Expr::Name(handler) = &args[0] else {
                return Err("timer requires a local callback name".into());
            };
            let (id, sig) = self
                .env
                .functions
                .get(handler)
                .cloned()
                .ok_or("unknown timer callback")?;
            if !self.env.async_ids.contains(&id) || !sig.args.is_empty() || sig.result.is_some() {
                return Err("timer callback must be async, parameterless and void".into());
            }
            if start {
                require(self.expr(&args[1])?, Type::Int)?;
                require(self.expr(&args[2])?, Type::Bool)?;
                self.emit(ScheduleTimer(id))?;
            } else {
                self.emit(CancelTimer(id))?;
            }
            return Ok(None);
        }
        if alias.is_none() && !awaited && !deferred {
            if let Some(t) = numeric_type(name) {
                if args.len() != 1 {
                    return Err("numeric conversion arity".into());
                }
                if self.replay.is_none() {
                    if let Some(value) = direct_float_literal(&args[0], &t) {
                        self.emit(Const(value?))?;
                        return Ok(Some(t));
                    }
                }
                let src = self.expr(&args[0])?.ok_or("void conversion")?;
                if !data_ops::can_convert(&src, &t) {
                    return Err("numeric conversion required".into());
                }
                self.emit(Convert(t.clone()))?;
                return Ok(Some(t));
            }
            if let Some(t) = self.env.types.get(name).cloned() {
                if type_exports::is_template(&t) {
                    return Err("generic type requires arguments".into());
                }
                if interface_variants(&t).is_some() {
                    return self.wrap_interface(t, args).map(Some);
                }
                if matches!(&t, Type::Enum(..)) {
                    return self.enum_conversion(t, args).map(Some);
                }
                return self.aggregate(t, args).map(Some);
            }
            if name == "some" {
                if args.len() != 1 {
                    return Err("some requires one value".into());
                }
                let t = Type::Optional(Arc::new(self.expr(&args[0])?.ok_or("void optional")?));
                self.emit(Make(t.clone(), 1))?;
                return Ok(Some(t));
            }
            if let Some((op, arity)) = builtin(name) {
                if args.len() != arity {
                    return Err(format!(
                        "{name} takes {arity} argument{}, not {}",
                        if arity == 1 { "" } else { "s" },
                        args.len()
                    ));
                }
                return self.data(op, args).map(Some);
            }
        }
        if let Some(alias) = alias {
            if let Some(path) = self.env.allowed.get(alias) {
                if stdlib::reserved_path(path) {
                    let path = path.clone();
                    if let Some(net) = nexa::network_contract::NetOp::named(&path, name) {
                        if self.pure
                            || deferred
                            || (awaited && !self.asynchronous)
                            || (self.asynchronous && !awaited)
                        {
                            return Err("network requires a non-reactive synchronous call or await in async fn".into());
                        }
                        for feature in ["network", net.feature(), net.policy()] {
                            features::require_compiler_feature(
                                self.env.disabled_features,
                                feature,
                            )?;
                        }
                        if !net.build_enabled() {
                            return Err("network operation disabled by build profile".into());
                        }
                        let sig = net.signature();
                        if args.len() != sig.args.len() {
                            return Err(format!("argument count for {name}"));
                        }
                        for (e, t) in args.iter().zip(&sig.args) {
                            require(self.expr(e)?, t.clone())?;
                        }
                        let import = Import {
                            id: Id::symbol(
                                &format!("stdlib-import:{path}:{name}"),
                                if awaited { "async" } else { "" },
                            ),
                            target: net.id(),
                            asynchronous: awaited,
                            alias: path,
                            symbol: name.into(),
                            symbol_version: None,
                            signature: sig.clone(),
                        };
                        if !self.env.imports.contains(&import) {
                            self.env.imports.push(import.clone());
                        }
                        self.emit(if awaited {
                            AwaitImport(import.id)
                        } else {
                            CallImport(import.id)
                        })?;
                        return Ok(sig.result);
                    }
                    if let Some(process) = nexa::process_contract::ProcOp::named(&path, name) {
                        if self.pure
                            || deferred
                            || (awaited && !self.asynchronous)
                            || (self.asynchronous && !awaited)
                        {
                            return Err("processes require a non-reactive synchronous call or await in async fn".into());
                        }
                        for feature in [nexa::process_contract::FEATURE, "reference"] {
                            features::require_compiler_feature(
                                self.env.disabled_features,
                                feature,
                            )?;
                        }
                        if !process.build_enabled() {
                            return Err("processes disabled by build profile".into());
                        }
                        let sig = process.signature();
                        if args.len() != sig.args.len() {
                            return Err(format!("argument count for {name}"));
                        }
                        for (e, t) in args.iter().zip(&sig.args) {
                            require(self.expr(e)?, t.clone())?;
                        }
                        let import = Import {
                            id: Id::symbol(
                                &format!("stdlib-import:{path}:{name}"),
                                if awaited { "async" } else { "" },
                            ),
                            target: process.id(),
                            asynchronous: awaited,
                            alias: path,
                            symbol: name.into(),
                            symbol_version: None,
                            signature: sig.clone(),
                        };
                        if !self.env.imports.contains(&import) {
                            self.env.imports.push(import.clone());
                        }
                        self.emit(if awaited {
                            AwaitImport(import.id)
                        } else {
                            CallImport(import.id)
                        })?;
                        return Ok(sig.result);
                    }
                    if awaited || deferred {
                        return Err(
                            "standard functions are synchronous and cannot be deferred".into()
                        );
                    }
                    if path == "std/info" {
                        if self.pure {
                            return Err("Info queries not allowed in reactive expressions".into());
                        }
                        let query =
                            nexa::info::InfoQuery::named(name).ok_or("unknown Info query")?;
                        let sig = query.signature();
                        if args.len() != sig.args.len() {
                            return Err(format!("argument count for {name}"));
                        }
                        for (e, t) in args.iter().zip(&sig.args) {
                            require(self.expr(e)?, t.clone())?;
                        }
                        self.emit(Info(query))?;
                        return Ok(sig.result);
                    }
                    if let Some(id) = stdlib::typed_named(&path, name) {
                        if name != "Encode" {
                            return Err("Decode requires an explicit type argument".into());
                        }
                        if args.len() != 1 {
                            return Err("typed standard call requires one argument".into());
                        }
                        let ty = self.expr(&args[0])?.ok_or("void JSON value")?;
                        let sig = stdlib::typed_signature(id, &ty)?;
                        self.standard_import(&path, name, id, &sig, Some(&ty))?;
                        return Ok(sig.result);
                    }
                    let (id, sig) = stdlib::named(&path, name)
                        .ok_or_else(|| format!("unknown standard function {path}.{name}"))?;
                    if args.len() != sig.args.len() {
                        return Err(format!("argument count for {name}"));
                    }
                    if path == "std/crypto/utils" && name == "SecureZeroize" {
                        let pending = self.replay.take();
                        let compiled = self.zeroize_argument(&args[0]);
                        self.replay = pending;
                        compiled?;
                    } else {
                        for (e, t) in args.iter().zip(&sig.args) {
                            require(self.expr(e)?, t.clone())?;
                        }
                    }
                    self.standard_import(&path, name, id, &sig, None)?;
                    return Ok(sig.result);
                }
            }
        }
        if !awaited && !deferred {
            if let Some(alias) = alias {
                if let Some(t) = self.env.types.get(&format!("{alias}.{name}")).cloned() {
                    if type_exports::is_template(&t) {
                        return Err("generic type requires arguments".into());
                    }
                    if interface_variants(&t).is_some() {
                        return self.wrap_interface(t, args).map(Some);
                    }
                    if matches!(&t, Type::Enum(..)) {
                        return self.enum_conversion(t, args).map(Some);
                    }
                    return self.aggregate(t, args).map(Some);
                }
            }
        }
        if self.pure {
            return Err("calls not allowed in reactive expressions".into());
        }
        if awaited && !self.asynchronous {
            return Err("await requires async fn".into());
        }
        let (mut op, sig) = if let Some(alias) = alias {
            let path = self
                .env
                .allowed
                .get(alias)
                .ok_or_else(|| format!("undeclared import {alias}"))?;
            if let Some(lib) = self.env.libraries.get(path) {
                let f = lib
                    .default_function_export(name)
                    .ok_or_else(|| format!("unknown export {alias}.{name}"))?;
                if f.asynchronous != awaited {
                    return Err("async library function must be awaited; synchronous function cannot be awaited".into());
                }
                let import = Import {
                    asynchronous: f.asynchronous,
                    id: Id::symbol(&format!("import:{alias}"), name),
                    target: Id::symbol("function", name),
                    alias: path.clone(),
                    symbol: name.clone(),
                    symbol_version: Some(f.version),
                    signature: f.signature.clone(),
                };
                if !self.env.imports.contains(&import) {
                    self.env.imports.push(import.clone());
                }
                (
                    if awaited {
                        AwaitImport(import.id)
                    } else {
                        CallImport(import.id)
                    },
                    import.signature,
                )
            } else {
                let h = self
                    .env
                    .registry
                    .named_function(path, name)
                    .ok_or_else(|| format!("unknown host function {alias}.{name}"))?
                    .clone();
                if !self.env.hosts.contains(&h) {
                    self.env.hosts.push(h.clone());
                }
                (
                    {
                        if self.asynchronous && !awaited {
                            return Err("host call in async fn requires await".into());
                        }
                        if awaited {
                            AwaitHost(h.id)
                        } else {
                            CallHost(h.id)
                        }
                    },
                    h.signature,
                )
            }
        } else {
            let (i, sig) = self
                .env
                .functions
                .get(name)
                .ok_or_else(|| format!("unknown function {name}"))?;
            {
                let is_async = self.env.async_ids.contains(i);
                if is_async != awaited {
                    return Err(
                        "async function must be awaited; synchronous function cannot be awaited"
                            .into(),
                    );
                }
                (if awaited { AwaitCall(*i) } else { Call(*i) }, sig.clone())
            }
        };
        if deferred {
            if sig.result.is_some() {
                return Err("defer requires a void function".into());
            }
            op = match op {
                Call(id) => DeferCall(id),
                CallImport(id) => DeferImport(id),
                _ => return Err("defer requires a synchronous Nexa function".into()),
            };
        }
        if args.len() != sig.args.len() {
            return Err(format!("argument count for {name}"));
        }
        for (e, t) in args.iter().zip(&sig.args) {
            require(self.expr(e)?, t.clone())?;
        }
        self.emit(op)?;
        Ok(sig.result)
    }
    fn enum_conversion(&mut self, t: Type, args: &[Expr]) -> Result<Type> {
        if args.len() != 1 {
            return Err("enum conversion requires one value".into());
        }
        let source = self.expr(&args[0])?.ok_or("void enum conversion")?;
        if !data_ops::can_convert(&source, &t) {
            return Err("invalid enum conversion".into());
        }
        self.emit(Op::Convert(t.clone()))?;
        Ok(t)
    }

    /// Converts one expression in `args` (`&[Expr]`) to interface representation `t` (`Type`).
    ///
    /// Returns `Result<Type>` with the interface type. Emits a variant index and optional
    /// payload fields using a temporary local. Rejects reactive use, incorrect arity, void
    /// values and values that do not implement the interface; may partially emit bytecode on
    /// failure.
    #[cfg(feature = "without-interfaces")]
    fn wrap_interface(&mut self, t: Type, args: &[Expr]) -> Result<Type> {
        Err("feature disabled by compiler profile: interfaces".into())
    }
    #[cfg(not(feature = "without-interfaces"))]
    fn wrap_interface(&mut self, t: Type, args: &[Expr]) -> Result<Type> {
        if self.pure || args.len() != 1 {
            return Err(
                "interface conversion requires one value outside reactive expressions".into(),
            );
        }
        // Represent the interface value with a discriminator and one populated optional
        // variant.
        let variants = interface_variants(&t).ok_or("expected interface")?;
        let actual = self.expr(&args[0])?.ok_or("void interface value")?;
        let i = variants
            .iter()
            .position(|v| v == &actual)
            .ok_or("value does not implement interface")?;
        let slot = self.temp(actual)?;
        self.emit(Op::StoreLocal(slot))?;
        self.emit(Op::Const(Value::Int(i as i64)))?;
        for (j, ty) in variants.into_iter().enumerate() {
            let optional = Type::Optional(Arc::new(ty));
            if i == j {
                self.emit(Op::LoadLocal(slot))?;
                self.emit(Op::Make(optional, 1))?;
            } else {
                self.emit(Op::Make(optional, 0))?;
            }
        }
        let Type::Struct(_, f) = &t else {
            unreachable!()
        };
        self.emit(Op::Make(t.clone(), f.len() as u64))?;
        Ok(t)
    }
    /// Compiles a method on `receiver` (`&Expr`) named `name` (`&str`), with `args` (`&[Expr]`)
    /// and `awaited`/`deferred` flags (`bool`).
    ///
    /// Returns `Result<Option<Type>>`. Resolves a local or uniquely matching exported library
    /// method, validates receiver, arguments and call mode, and emits the corresponding call
    /// opcode. May register imports; rejects ambiguous or unknown methods, invalid signatures
    /// and reactive use.
    #[cfg(feature = "without-methods")]
    fn method_call(
        &mut self,
        receiver: &Expr,
        name: &str,
        args: &[Expr],
        awaited: bool,
        deferred: bool,
    ) -> Result<Option<Type>> {
        Err("feature disabled by compiler profile: methods".into())
    }
    #[cfg(not(feature = "without-methods"))]
    fn method_call(
        &mut self,
        receiver: &Expr,
        name: &str,
        args: &[Expr],
        awaited: bool,
        deferred: bool,
    ) -> Result<Option<Type>> {
        if self.pure {
            return Err("methods not allowed in reactive expressions".into());
        }
        let ty = if self.replay.is_none() {
            if let Some((slot, ty)) = self.instance_method_receiver(receiver, name) {
                self.emit(Op::LoadLocal(slot))?;
                ty
            } else {
                self.expr(receiver)?.ok_or("void receiver")?
            }
        } else {
            self.expr(receiver)?.ok_or("void receiver")?
        };
        let owner = match &ty {
            Type::Reference(ReferenceType::StructInstance(owner)) => owner.as_ref(),
            _ => &ty,
        };
        let Type::Struct(n, _) = owner else {
            return Err("method requires struct receiver".into());
        };
        let symbol = method_name(n, name);
        let (id, sig, asynchronous, imported) =
            if let Some((id, sig)) = self.env.functions.get(&symbol).cloned() {
                (id, sig, self.env.async_ids.contains(&id), false)
            } else {
                let mut found = None;
                for path in self.env.allowed.values() {
                    if let Some(lib) = self.env.libraries.get(path) {
                        if let Some(f) = lib
                            .default_function_export(&symbol)
                            .filter(|f| f.signature.args.first() == Some(&ty))
                        {
                            if found.is_some() {
                                return Err("ambiguous library method".into());
                            }
                            found = Some((path.clone(), f.clone()));
                        }
                    }
                }
                let (path, f) = found.ok_or_else(|| {
                    // A generic or library type has no written name here.
                    if type_exports::internal(n) {
                        format!("unknown method {name}")
                    } else {
                        format!("unknown method {n}.{name}")
                    }
                })?;
                let import = Import {
                    id: Id::symbol(&format!("method-import:{path}"), &symbol),
                    target: Id::symbol("function", &symbol),
                    asynchronous: f.asynchronous,
                    alias: path,
                    symbol,
                    symbol_version: Some(f.version),
                    signature: f.signature.clone(),
                };
                if !self.env.imports.contains(&import) {
                    self.env.imports.push(import.clone());
                }
                (import.id, import.signature, import.asynchronous, true)
            };
        if matches!(
            sig.args.first(),
            Some(Type::Reference(ReferenceType::StructInstance(_)))
        ) && sig.args.first() != Some(&ty)
        {
            return Err("event-emitting method requires a local instance receiver".into());
        }
        if sig.args.first() != Some(&ty)
            || sig.args.len() != args.len() + 1
            || asynchronous != awaited
            || (awaited && !self.asynchronous)
            || (deferred && (awaited || sig.result.is_some()))
        {
            return Err("method signature or async mismatch".into());
        }
        let nested = if matches!(&ty, Type::Reference(ReferenceType::StructInstance(_))) {
            self.nested_method_slot(receiver)
        } else {
            None
        };
        if let Some((root, path, _)) = &nested {
            if self.nested_assignment_root == Some(*root) {
                return Err("nested instance method cannot mutate the root of an active aggregate assignment".into());
            }
            if deferred {
                return Err("deferred nested instance methods are not supported".into());
            }
            if self.nested_instances.keys().any(|(slot, child)| {
                slot == root && child.len() > path.len() && child.starts_with(path)
            }) {
                return Err(
                    "nested instance method cannot mutate an ancestor of another tracked instance"
                        .into(),
                );
            }
        }
        for (e, t) in args.iter().zip(&sig.args[1..]) {
            require(self.expr(e)?, t.clone())?;
        }
        self.emit(match (imported, deferred, awaited) {
            (true, true, _) => Op::DeferImport(id),
            (true, false, true) => Op::AwaitImport(id),
            (true, false, false) => Op::CallImport(id),
            (false, true, _) => Op::DeferCall(id),
            (false, false, true) => Op::AwaitCall(id),
            (false, false, false) => Op::Call(id),
        })?;
        if let Some((root, path, slot)) = nested {
            self.write_nested_method_record(root, &path, slot)?;
        }
        Ok(sig.result)
    }
    /// Compiles operand expressions `args` (`&[Expr]`) and validates data instruction `op`
    /// (`Op`) against their inferred types.
    ///
    /// Returns `Result<Type>` for the single resulting stack value. Emits operand and operation
    /// bytecode; rejects void operands, invalid operations or an unexpected result count.
    fn data(&mut self, op: Op, args: &[Expr]) -> Result<Type> {
        let mut ts = vec![];
        for e in args {
            ts.push(self.expr(e)?.ok_or("void aggregate operand")?);
        }
        if !data_ops::check(&op, &mut ts)? || ts.len() != 1 {
            return Err("aggregate argument count".into());
        }
        self.emit(op)?;
        Ok(ts.pop().unwrap())
    }
    /// Compiles aggregate construction of type `t` (`Type`) using `args` (`&[Expr]`).
    ///
    /// Returns `Result<Type>` after coercing supported integer literals and validating the
    /// `Make` operation. Emits bytecode through `data`; rejects invalid conversions, excessive
    /// literal size or incompatible operands.
    fn aggregate(&mut self, t: Type, args: &[Expr]) -> Result<Type> {
        self.aggregate_refs(t, &args.iter().collect::<Vec<_>>())
    }
    /// Emits a typed constructor using borrowed operand expressions and literal coercions.
    fn aggregate_refs(&mut self, t: Type, args: &[&Expr]) -> Result<Type> {
        let expected = aggregate_expected(&t, args.len());
        let mut ts = Vec::new();
        for (i, e) in args.iter().enumerate() {
            // Literal coercion happens before emission. In replay mode the
            // iterative driver has already performed the same coercion.
            let ty = if self.replay.is_none() {
                match (e, expected.get(i).and_then(|v| *v)) {
                    (expr, Some(ty)) if is_direct_float_literal(expr, ty) => {
                        self.emit(Op::Const(direct_float_literal(expr, ty).unwrap()?))?;
                        ty.clone()
                    }
                    (
                        Expr::Val(Value::Int(_)),
                        Some(ty @ (Type::Byte | Type::Float64 | Type::Float(_))),
                    ) => {
                        let Expr::Val(v) = e else { unreachable!() };
                        let v = data_ops::convert(v.clone(), ty)?;
                        self.emit(Op::Const(v))?;
                        (*ty).clone()
                    }
                    _ => self.expr(e)?.ok_or("void aggregate operand")?,
                }
            } else {
                self.expr(e)?.ok_or("void aggregate operand")?
            };
            ts.push(ty);
        }
        let op = Op::Make(t, u64::try_from(args.len()).map_err(|_| "literal limit")?);
        if !data_ops::check(&op, &mut ts)? || ts.len() != 1 {
            return Err("aggregate argument count".into());
        }
        self.emit(op)?;
        Ok(ts.pop().unwrap())
    }
    // The existing verifier requires an empty operand stack at loop boundaries.
    // Emit ordinary private functions so spread works even inside larger expressions
    // without disturbing the caller's stack. Both operands are evaluated once.
    fn slice_helper(&mut self, spread: bool, source: Type, result: Type) -> Result<()> {
        let kind = if spread { "append_spread" } else { "slice_end" };
        let key = binary::type_key(std::slice::from_ref(&source));
        let name = format!("_nexa_{kind}_{}", Id::symbol(kind, &key));
        let id = Id::symbol("function", &name);
        if !self.env.slice_helpers.iter().any(|f| f.id == id) {
            let args = if spread {
                vec![source.clone(), source]
            } else {
                vec![source, Type::Int]
            };
            let mut locals = args.clone();
            use Op::*;
            let code = if spread {
                locals.push(Type::Int);
                vec![
                    Const(Value::Int(0)),
                    StoreLocal(2),
                    LoopEnter, // 2
                    LoadLocal(2),
                    LoadLocal(1),
                    Len,
                    Lt(Type::Int),
                    JumpFalse(19),
                    LoadLocal(0),
                    LoadLocal(1),
                    LoadLocal(2),
                    Index,
                    Append,
                    StoreLocal(0),
                    LoadLocal(2),
                    Const(Value::Int(1)),
                    Add(Type::Int),
                    StoreLocal(2),
                    LoopBack(2),
                    LoadLocal(0),
                    Return,
                ] // 19: loop exit
            } else {
                vec![LoadLocal(0), LoadLocal(1), LoadLocal(0), Len, Slice, Return]
            };
            self.env.slice_helpers.push(Function {
                id,
                name,
                exported: false,
                owner: None,
                asynchronous: false,
                signature: Signature {
                    args,
                    result: Some(result),
                },
                locals,
                code,
            });
        }
        self.emit(Op::Call(id))?;
        Ok(())
    }
    /// Allocates an unnamed compiler temporary of type `t` (`Type`) in the local type table.
    ///
    /// Returns its slot as `Result<u64>`; rejects allocations exceeding the local limit. Does
    /// not itself emit an instruction.
    fn temp(&mut self, t: Type) -> Result<u64> {
        let i = self.locals.len() as u64;
        self.locals.push(t);
        Ok(i)
    }
    /// Writes the value of `e` for an update of local `root` and returns the
    /// instruction that pushes it: the expression's own `Const` or `LoadLocal`
    /// of another local when it is just that, else a load of a new temporary
    /// that holds the value. Records each temporary in `temporaries`.
    fn update_operand(
        &mut self,
        e: &Expr,
        ty: &Type,
        root: u64,
        temporaries: &mut Vec<(u64, Type)>,
    ) -> Result<Op> {
        if let Some(value) = direct_float_literal(e, ty) {
            return Ok(Op::Const(value?));
        }
        let start = self.code.len();
        require(self.expr(e)?, ty.clone())?;
        if self.code.len() == start + 1 {
            match &self.code[start] {
                Op::Const(_) => return Ok(self.code.pop().ok_or("update operand")?),
                Op::LoadLocal(i) if *i != root => {
                    return Ok(self.code.pop().ok_or("update operand")?)
                }
                _ => {}
            }
        }
        let slot = self.temp(ty.clone())?;
        self.emit(Op::StoreLocal(slot))?;
        temporaries.push((slot, ty.clone()));
        Ok(Op::LoadLocal(slot))
    }
    /// The local that `n` names, if it can be updated in place: not a struct
    /// instance and not the root of nested instances.
    fn in_place_local(&self, n: &str) -> Option<(u64, Type)> {
        let (slot, ty) = self.names.get(n).cloned()?;
        if self.instance_slot_group(slot).is_some()
            || self.nested_instances.keys().any(|(root, _)| *root == slot)
        {
            return None;
        }
        Some((slot, ty))
    }
    /// The argument `x` of `append(p, x)` when `value` is that call and `p` is
    /// `name` indexed by `keys`. Keys must be literals or locals, so reading
    /// `p` once for the update gives what reading it again would.
    fn appended_to<'e>(&self, value: &'e Expr, name: &str, keys: &[&Expr]) -> Option<&'e Expr> {
        let Expr::Call(None, call, args) = value else {
            return None;
        };
        let [path, member] = args.as_slice() else {
            return None;
        };
        if call != "append" {
            return None;
        }
        let mut path = path;
        for key in keys.iter().rev() {
            let Expr::Index(receiver, own) = path else {
                return None;
            };
            let same = match (own.as_ref(), key) {
                (Expr::Val(a), Expr::Val(b)) => a == b,
                (Expr::Name(a), Expr::Name(b)) => a == b && self.names.contains_key(a),
                _ => false,
            };
            if !same {
                return None;
            }
            path = receiver;
        }
        matches!(path, Expr::Name(n) if n == name).then_some(member)
    }
    /// Compiles `v[k1]...[kn] = x` and `v[k1]...[kn] = append(v[k1]...[kn], x)`
    /// (also with no keys) for local `v` so that each collection on the path
    /// is changed in place when nothing else shares it. Like in Go, the keys
    /// and `x` are evaluated first, in order. Then `TakeLocal v`; one
    /// `TakeIndex` for each collection that is not changed itself; `SetIndex`
    /// or `Append` for the change; one `SetIndex` to put each taken collection
    /// back; `StoreLocal v`. Returns `false`, writing nothing, for paths with
    /// fields, maps inside the path, state roots and struct instances.
    fn assign_in_place(&mut self, left: &Expr, right: &Expr) -> Result<bool> {
        let mut keys = vec![];
        let mut target = left;
        while let Expr::Index(receiver, key) = target {
            keys.push(key.as_ref());
            target = receiver;
        }
        keys.reverse();
        let Expr::Name(name) = target else {
            return Ok(false);
        };
        let appended = self.appended_to(right, name, &keys);
        if keys.is_empty() && appended.is_none() {
            return Ok(false);
        }
        let Some((root, mut ty)) = self.in_place_local(name) else {
            return Ok(false);
        };
        let mut key_types = vec![];
        for i in 0..keys.len() {
            let last = i + 1 == keys.len() && appended.is_none();
            let (key, member) = match &ty {
                Type::Array(_, e) | Type::Slice(e) => (Type::Int, (**e).clone()),
                Type::Map(k, v) if last => ((**k).clone(), (**v).clone()),
                _ => return Ok(false),
            };
            key_types.push(key);
            ty = member;
        }
        let value_type = match (&ty, appended) {
            (Type::Slice(element), Some(_)) => (**element).clone(),
            (_, Some(_)) => return Ok(false),
            (_, None) => ty.clone(),
        };
        let mut temporaries = vec![];
        let mut operands = vec![];
        for (key, key_type) in keys.iter().zip(&key_types) {
            operands.push(self.update_operand(key, key_type, root, &mut temporaries)?);
        }
        let value = self.update_operand(
            appended.unwrap_or(right),
            &value_type,
            root,
            &mut temporaries,
        )?;
        self.emit(Op::TakeLocal(root))?;
        let set = if appended.is_some() {
            None
        } else {
            Some(operands.pop().ok_or("update key")?)
        };
        let depth = operands.len();
        for key in operands {
            self.emit(key)?;
            self.emit(Op::TakeIndex)?;
        }
        if let Some(key) = set {
            self.emit(key)?;
            self.emit(value)?;
            self.emit(Op::SetIndex)?;
        } else {
            self.emit(value)?;
            self.emit(Op::Append)?;
        }
        for _ in 0..depth {
            self.emit(Op::SetIndex)?;
        }
        self.emit(Op::StoreLocal(root))?;
        for (slot, ty) in temporaries {
            self.release_temp(slot, &ty)?;
        }
        Ok(true)
    }
    // Evaluate the receiver and every index exactly once, then rebuild the immutable
    // path from the leaf to its root. Only the final store changes visible state.
    /// Compiles an assignment from `right` (`&Expr`) into field or index path `left` (`&Expr`).
    ///
    /// Returns `Result<()>`. Emits instructions to evaluate receivers and keys once,
    /// reconstruct immutable aggregates from leaf to root, then store the final value. Rejects
    /// unknown or read-only roots, unsupported nested map updates, invalid paths or types and
    /// resource limits. May allocate temporaries and partially emit code before an error.
    fn assign(&mut self, left: &Expr, right: &Expr) -> Result<()> {
        if self.assign_in_place(left, right)? {
            return Ok(());
        }
        /// One field or index traversal in a nested assignment target.
        enum Step<'a> {
            Field(&'a str),
            Index(&'a Expr),
        }
        /// Extracts the root variable name from assignment expression `e` (`&Expr` with
        /// lifetime `a`), appending field and index steps to `out` (`&mut Vec<Step>` of the
        /// same lifetime) in root-to-leaf order.
        ///
        /// Returns `Result<&str>` borrowing the root name from the expression. Rejects
        /// expressions not rooted in a variable.
        fn path<'a>(e: &'a Expr, out: &mut Vec<Step<'a>>) -> Result<&'a str> {
            match e {
                Expr::Name(n) => Ok(n),
                Expr::Field(a, n) => {
                    let root = path(a, out)?;
                    out.push(Step::Field(n));
                    Ok(root)
                }
                Expr::Index(a, k) => {
                    let root = path(a, out)?;
                    out.push(Step::Index(k));
                    Ok(root)
                }
                _ => Err("assignment requires a variable root".into()),
            }
        }
        let mut steps = vec![];
        let root = path(left, &mut steps)?;
        let (load, store, mut t) = if let Some((i, t)) = self.names.get(root).cloned() {
            (Op::LoadLocal(i), Op::StoreLocal(i), t)
        } else if let Some((i, t)) = self.env.states.get(root).cloned() {
            if self.env.readonly.contains(root) {
                return Err("props are read-only".into());
            }
            (Op::LoadState(i), Op::StoreState(i), t)
        } else {
            return Err("unknown assignment root".into());
        };
        let instance = match &load {
            Op::LoadLocal(slot) => self.instance_slot_group(*slot).map(|group| (*slot, group)),
            _ => None,
        };
        let nested_root = match &load {
            Op::LoadLocal(slot) if self.nested_instances.keys().any(|(root, _)| root == slot) => {
                Some(*slot)
            }
            _ => None,
        };
        let mut changed_fields = Vec::new();
        let mut complete_path = true;
        self.nested_assignment_root = nested_root;
        self.emit(load)?;
        if let Some((_, group)) = instance {
            self.instance_op(features::STRUCT_INSTANCE_READ, group, None, None)?;
        }
        let mut reverse = vec![];
        for (i, step) in steps.iter().enumerate() {
            let last = i + 1 == steps.len();
            let receiver = t.clone();
            let slot = self.temp(receiver.clone())?;
            self.emit(Op::StoreLocal(slot))?;
            let (op, key, child) = match step {
                Step::Field(name) => {
                    let f = field_index(&receiver, name)?;
                    if complete_path {
                        changed_fields.push(f);
                    }
                    if !last {
                        self.emit(Op::LoadLocal(slot))?;
                        self.emit(Op::Field(f))?;
                    }
                    (Op::SetField(f), None, receiver.field(f)?)
                }
                Step::Index(expr) => {
                    complete_path = false;
                    let (kt, child) = match &receiver {
                        Type::Array(_, e) | Type::Slice(e) => (Type::Int, (**e).clone()),
                        Type::Map(k, v) if last => ((**k).clone(), (**v).clone()),
                        Type::Map(..) => {
                            return Err(
                                "nested map update requires an explicit unwrap and set".into()
                            )
                        }
                        _ => return Err("invalid assignment index".into()),
                    };
                    require(self.expr(expr)?, kt.clone())?;
                    let key = self.temp(kt)?;
                    self.emit(Op::StoreLocal(key))?;
                    if !last {
                        self.emit(Op::LoadLocal(slot))?;
                        self.emit(Op::LoadLocal(key))?;
                        self.emit(Op::Index)?;
                    }
                    (Op::SetIndex, Some(key), child)
                }
            };
            reverse.push((receiver, slot, key, op));
            t = child;
        }
        if let Some(value) = direct_float_literal(right, &t) {
            self.emit(Op::Const(value?))?;
        } else {
            require(self.expr(right)?, t.clone())?;
        }
        // Rebuild each enclosing aggregate before writing the root, so intermediate updates
        // remain local to the expression.
        let mut temporaries = vec![];
        for (receiver, slot, key, op) in reverse.into_iter().rev() {
            temporaries.push((slot, receiver.clone()));
            temporaries.push((self.locals.len() as u64, t.clone()));
            let value = self.temp(t)?;
            self.emit(Op::StoreLocal(value))?;
            self.emit(Op::LoadLocal(slot))?;
            if let Some(k) = key {
                self.emit(Op::LoadLocal(k))?;
            }
            self.emit(Op::LoadLocal(value))?;
            self.emit(op)?;
            t = receiver;
        }
        if let Some((slot, group)) = instance {
            temporaries.push((self.locals.len() as u64, t.clone()));
            let value = self.temp(t)?;
            self.emit(Op::StoreLocal(value))?;
            self.emit(Op::LoadLocal(slot))?;
            self.emit(Op::LoadLocal(value))?;
            self.instance_op(features::STRUCT_INSTANCE_WRITE, group, None, None)?;
        } else {
            self.emit(store)?;
        }
        if let Some(root) = nested_root {
            self.refresh_nested_instances(root, &changed_fields, complete_path)?;
        }
        for (slot, ty) in temporaries {
            self.release_temp(slot, &ty)?;
        }
        self.nested_assignment_root = None;
        Ok(())
    }
    /// Compiles statements `body` (`&[Stmt]`) in order into `Result<bool>` indicating whether
    /// the final control path is terminal. Emits bytecode, updates names, constants, local
    /// slots and control-flow patch lists. Validates event signatures, assignments, return
    /// types, declaration uniqueness and control-flow placement. Rejects unreachable statements
    /// and propagates emission or type errors; does not roll back partial compiler state.
    /// Whether `at` lies in a `#jit` block; the blocks around it count as used.
    fn in_jit_block(&self, at: At) -> bool {
        let mut inside = false;
        for (index, &(source, start, end)) in self.env.jit_blocks.iter().enumerate() {
            if source == at.source && (start..=end).contains(&at.line) {
                self.env.jit_used.borrow_mut().insert(index);
                inside = true;
            }
        }
        inside
    }
    fn block(&mut self, body: &[Statement]) -> Result<bool> {
        let mut at = At::default();
        self.statements(body, &mut at)
            .map_err(|error| at.locate(error))
    }
    /// The work of `block`; `at` follows the statement being compiled.
    fn statements(&mut self, body: &[Statement], at: &mut At) -> Result<bool> {
        type Names = BTreeMap<String, (u64, Type)>;
        type Constants = BTreeMap<String, Value>;
        type LocalRegistry = (BTreeMap<String, NsiFunction>, BTreeMap<String, NsiEvent>);
        struct SwitchState<'s> {
            ty: Type,
            slot: u64,
            at: At,
            cases: &'s [(Vec<Expr>, Vec<Statement>)],
            default: &'s [Statement],
            ends: Vec<usize>,
            terminal: bool,
        }
        enum Work<'s> {
            Block(&'s [Statement]),
            Next(&'s [Statement]),
            Scoped(&'s [Statement]),
            Restore(Names, Constants, LocalRegistry),
            If(&'s [Branch], &'s [Statement]),
            IfThen(usize, &'s [Branch], &'s [Statement]),
            IfElse(usize, bool, Option<usize>),
            RangeEnd {
                names: Names,
                constants: Constants,
                source: u64,
                source_type: Type,
                index: u64,
                entry: usize,
                exit: usize,
            },
            LoopEnd {
                names: Names,
                constants: Constants,
                post: &'s [Statement],
                entry: usize,
                exit: usize,
                kind: nexa::execution::LoopKind,
            },
            SwitchNext(SwitchState<'s>),
            SwitchCase(SwitchState<'s>, usize),
            SwitchEnd(SwitchState<'s>),
            /// End of the statement list that opened code marked for the JIT.
            JitClose,
        }
        let mut work = vec![Work::Block(body)];
        let mut terminal = false;
        while let Some(step) = work.pop() {
            let s = match step {
                Work::Block(body) => {
                    terminal = false;
                    work.push(Work::Next(body));
                    continue;
                }
                Work::Next(body) => {
                    let Some((stmt, rest)) = body.split_first() else {
                        continue;
                    };
                    if terminal {
                        return Err("unreachable statement".into());
                    }
                    // Statements the compiler wrote itself have no line and stay
                    // where they are.
                    let marked = stmt.at.line != 0 && self.in_jit_block(stmt.at);
                    if stmt.at.line != 0 && !self.jit_whole {
                        if marked && !self.jit_open {
                            self.emit(Op::JitMark)?;
                            self.jit_open = true;
                            work.push(Work::JitClose);
                        } else if !marked && self.jit_open {
                            self.emit(Op::JitEnd)?;
                            self.jit_open = false;
                        }
                    }
                    if !rest.is_empty() {
                        work.push(Work::Next(rest));
                    }
                    *at = stmt.at;
                    &stmt.what
                }
                Work::JitClose => {
                    if self.jit_open && !self.jit_whole {
                        self.emit(Op::JitEnd)?;
                        self.jit_open = false;
                    }
                    continue;
                }
                Work::Scoped(body) => {
                    work.push(Work::Restore(
                        self.names.clone(),
                        self.constants.clone(),
                        (
                            self.local_nsi_functions.clone(),
                            self.local_nsi_events.clone(),
                        ),
                    ));
                    work.push(Work::Block(body));
                    continue;
                }
                Work::Restore(names, constants, (functions, events)) => {
                    if !terminal {
                        self.release_instance_scope(&names)?;
                    }
                    self.names = names;
                    self.constants = constants;
                    self.local_nsi_functions = functions;
                    self.local_nsi_events = events;
                    continue;
                }
                Work::If(branches, otherwise) => {
                    let Some(((from, condition, body), rest)) = branches.split_first() else {
                        work.push(Work::Scoped(otherwise));
                        continue;
                    };
                    *at = *from;
                    terminal = false;
                    require(self.expr(condition)?, Type::Bool)?;
                    let jf = self.emit(Op::JumpFalse(0))?;
                    work.push(Work::IfThen(jf, rest, otherwise));
                    work.push(Work::Scoped(body));
                    continue;
                }
                Work::IfThen(jf, rest, otherwise) => {
                    let ta = terminal;
                    let jump = if !ta && (!rest.is_empty() || !otherwise.is_empty()) {
                        Some(self.emit(Op::Jump(0))?)
                    } else {
                        None
                    };
                    self.patch(jf)?;
                    work.push(Work::IfElse(jf, ta, jump));
                    work.push(Work::If(rest, otherwise));
                    continue;
                }
                Work::IfElse(jf, ta, jump) => {
                    if let Some(j) = jump {
                        self.patch(j)?;
                    }
                    // A join exists if at least one branch continues. Pending
                    // break/continue branches to enclosing constructs must not
                    // be captured by a structured SKIP region. Already resolved
                    // branches of nested ranges and switches are local to it.
                    let escapes = self.control.iter().any(|c| {
                        c.breaks.last().is_some_and(|i| *i > jf)
                            || c.continues
                                .as_ref()
                                .and_then(|v| v.last())
                                .is_some_and(|i| *i > jf)
                    });
                    if !(escapes || ta && terminal) {
                        let Op::JumpFalse(other) = self.code[jf] else {
                            return Err("internal conditional patch".into());
                        };
                        let end = u64::try_from(self.code.len()).map_err(|_| "jump range")?;
                        // A terminal true arm may have no closing Jump. A
                        // Return delimiter is the independently verifiable form.
                        if other == end
                            || jump.is_some()
                            || matches!(self.code[limits::position(other) - 1], Op::Return)
                        {
                            self.code[jf] = Op::JumpFalseBlock(other, end);
                        }
                    }
                    terminal = ta && terminal;
                    continue;
                }
                #[cfg(feature = "without-loop-range")]
                Work::RangeEnd { .. } => {
                    return Err("feature disabled by compiler profile: loop.range".into())
                }
                #[cfg(not(feature = "without-loop-range"))]
                Work::RangeEnd {
                    names,
                    constants,
                    source,
                    source_type,
                    index,
                    entry,
                    exit,
                } => {
                    let control = self.control.pop().ok_or("missing range control")?;
                    let continues = control.continues.ok_or("missing range continuations")?;
                    if !terminal || !continues.is_empty() {
                        for i in continues {
                            self.patch(i)?;
                        }
                        // Each range iteration owns a fresh value identity.
                        self.release_instance_scope(&names)?;
                        self.emit(Op::LoadLocal(index))?;
                        self.emit(Op::Const(Value::Int(1)))?;
                        self.emit(Op::Add(Type::Int))?;
                        self.emit(Op::StoreLocal(index))?;
                        self.emit(Op::LoopBack(
                            u64::try_from(entry).map_err(|_| "loop entry range")?,
                        ))?;
                    }
                    self.patch(exit)?;
                    for i in control.breaks {
                        self.patch(i)?;
                    }
                    self.loop_regions.push((
                        u64::try_from(entry).map_err(|_| "loop entry range")?,
                        u64::try_from(self.code.len()).map_err(|_| "loop end range")?,
                        nexa::execution::LoopKind::Range,
                    ));
                    self.release_temp(source, &source_type)?;
                    self.release_instance_scope(&names)?;
                    self.names = names;
                    self.constants = constants;
                    terminal = false;
                    continue;
                }
                Work::LoopEnd {
                    names,
                    constants,
                    post,
                    entry,
                    exit,
                    kind,
                } => {
                    let control = self.control.pop().ok_or("missing loop control")?;
                    let continues = control.continues.ok_or("missing loop continuations")?;
                    if !terminal || !continues.is_empty() {
                        for i in continues {
                            self.patch(i)?;
                        }
                        if self.block(post)? {
                            return Err("loop update must not terminate".into());
                        }
                        self.emit(Op::LoopBack(
                            u64::try_from(entry).map_err(|_| "loop entry range")?,
                        ))?;
                    }
                    self.patch(exit)?;
                    for i in control.breaks {
                        self.patch(i)?;
                    }
                    self.loop_regions.push((
                        u64::try_from(entry).map_err(|_| "loop entry range")?,
                        u64::try_from(self.code.len()).map_err(|_| "loop end range")?,
                        kind,
                    ));
                    self.release_instance_scope(&names)?;
                    self.names = names;
                    self.constants = constants;
                    terminal = false;
                    continue;
                }
                Work::SwitchNext(mut state) => {
                    *at = state.at;
                    if let Some(((labels, body), rest)) = state.cases.split_first() {
                        state.cases = rest;
                        let mut hits = vec![];
                        for label in labels {
                            self.emit(Op::LoadLocal(state.slot))?;
                            require(self.expr(label)?, state.ty.clone())?;
                            self.emit(Op::Eq(state.ty.clone()))?;
                            let skip = self.emit(Op::JumpFalse(0))?;
                            hits.push(self.emit(Op::Jump(0))?);
                            self.patch(skip)?;
                        }
                        let miss = self.emit(Op::Jump(0))?;
                        for hit in hits {
                            self.patch(hit)?;
                        }
                        work.push(Work::SwitchCase(state, miss));
                        work.push(Work::Scoped(body));
                    } else {
                        let default = state.default;
                        work.push(Work::SwitchEnd(state));
                        work.push(Work::Scoped(default));
                    }
                    continue;
                }
                Work::SwitchCase(mut state, miss) => {
                    state.terminal &= terminal;
                    if !terminal {
                        state.ends.push(self.emit(Op::Jump(0))?);
                    }
                    self.patch(miss)?;
                    work.push(Work::SwitchNext(state));
                    continue;
                }
                Work::SwitchEnd(mut state) => {
                    let control = self.control.pop().ok_or("missing switch control")?;
                    terminal = state.terminal && terminal && control.breaks.is_empty();
                    state.ends.extend(control.breaks);
                    for end in state.ends {
                        self.patch(end)?;
                    }
                    continue;
                }
            };
            terminal = match s {
                Stmt::Registry(functions, events) => {
                    let mut contracts = contracts::Registry::default();
                    for (name, contract) in functions {
                        if self.env.nsi_functions.contains_key(name)
                            || self.env.nsi_events.contains_key(name)
                            || self.local_nsi_functions.contains_key(name)
                            || self.local_nsi_events.contains_key(name)
                            || self.names.contains_key(name)
                            || self.constants.contains_key(name)
                            || self.env.constants.contains_key(name)
                            || self.env.states.contains_key(name)
                            || self.env.types.contains_key(name)
                            || self.env.functions.contains_key(name)
                            || self.env.computed.contains_key(name)
                            || self.env.allowed.contains_key(name)
                        {
                            return Err(format!("conflicting NSI source alias {name}"));
                        }
                        let mut contract = contract.clone();
                        for ty in contract
                            .signature
                            .args
                            .iter_mut()
                            .chain(contract.signature.result.iter_mut())
                        {
                            *ty = resolve_type(ty, self.env.types, &mut vec![])?;
                        }
                        contracts.register_nsi_function(contract.clone())?;
                        self.local_nsi_functions.insert(name.clone(), contract);
                    }
                    for (name, contract) in events {
                        if self.env.nsi_functions.contains_key(name)
                            || self.env.nsi_events.contains_key(name)
                            || self.local_nsi_functions.contains_key(name)
                            || self.local_nsi_events.contains_key(name)
                            || self.names.contains_key(name)
                            || self.constants.contains_key(name)
                            || self.env.constants.contains_key(name)
                            || self.env.states.contains_key(name)
                            || self.env.types.contains_key(name)
                            || self.env.functions.contains_key(name)
                            || self.env.computed.contains_key(name)
                            || self.env.allowed.contains_key(name)
                        {
                            return Err(format!("conflicting NSI source alias {name}"));
                        }
                        let mut contract = contract.clone();
                        for ty in &mut contract.args {
                            *ty = resolve_type(ty, self.env.types, &mut vec![])?;
                        }
                        contracts.register_nsi_event(contract.clone())?;
                        self.local_nsi_events.insert(name.clone(), contract);
                    }
                    false
                }
                Stmt::InlineOpcode(text) => {
                    let op = assembly::inline_instruction(self, text)?;
                    let terminal = matches!(op, Op::Return);
                    self.emit(op)?;
                    terminal
                }
                Stmt::InstanceSubscribe(receiver, name, handler) => {
                    let (slot, group, event, types) = self.instance_receiver(receiver, name)?;
                    let (id, sig) = self
                        .env
                        .functions
                        .get(handler)
                        .ok_or("missing struct event handler")?;
                    if sig.args != types || sig.result.is_some() {
                        return Err("struct event handler signature mismatch".into());
                    }
                    let id = *id;
                    self.emit(Op::LoadLocal(slot))?;
                    self.instance_op(
                        features::STRUCT_INSTANCE_SUBSCRIBE,
                        group,
                        Some(event),
                        Some(id),
                    )?;
                    false
                }
                Stmt::InstanceEmit(receiver, name, args) => {
                    let (slot, group, event, types) = self.instance_receiver(receiver, name)?;
                    if args.len() != types.len() {
                        return Err("struct event argument count".into());
                    }
                    self.emit(Op::LoadLocal(slot))?;
                    for (expr, ty) in args.iter().zip(types) {
                        require(self.expr(expr)?, ty)?;
                    }
                    self.instance_op(features::STRUCT_INSTANCE_EMIT, group, Some(event), None)?;
                    false
                }
                Stmt::Emit(name, args) => {
                    let (id, types) =
                        if let Some(event) = self.env.events.iter().find(|e| &e.name == name) {
                            (event.id, event.args.clone())
                        } else if let Some(event) = self.env.module_events.iter().find(|e| {
                            if let Some((alias, symbol)) = name.split_once('.') {
                                e.name == symbol
                                    && e.source.as_ref().is_some_and(|path| {
                                        self.env.allowed.get(alias) == Some(path)
                                    })
                            } else {
                                e.source.is_none() && &e.name == name
                            }
                        }) {
                            (event.id, event.args.clone())
                        } else {
                            return Err("unknown emitted event".into());
                        };
                    if args.len() != types.len() {
                        return Err("event argument count".into());
                    }
                    for (expr, t) in args.iter().zip(types) {
                        require(self.expr(expr)?, t)?;
                    }
                    self.emit(Op::Emit(id))?;
                    false
                }
                Stmt::Break => {
                    if self.control.is_empty() {
                        return Err("break outside range or switch".into());
                    }
                    let floor = self.control.last().unwrap().local_floor;
                    self.release_instance_control(floor)?;
                    let jump = self.emit(Op::Jump(0))?;
                    self.control.last_mut().unwrap().breaks.push(jump);
                    true
                }
                Stmt::Continue => {
                    let i = self
                        .control
                        .iter()
                        .rposition(|c| c.continues.is_some())
                        .ok_or("continue outside range")?;
                    let floor = self.control[i].local_floor;
                    self.release_instance_control(floor)?;
                    let jump = self.emit(Op::Jump(0))?;
                    self.control[i].continues.as_mut().unwrap().push(jump);
                    true
                }
                Stmt::Const(n, t, e) => {
                    if self.local_nsi_functions.contains_key(n)
                        || self.local_nsi_events.contains_key(n)
                        || self.names.contains_key(n)
                        || self.constants.contains_key(n)
                        || self.env.constants.contains_key(n)
                        || self.env.states.contains_key(n)
                        || self.env.computed.contains_key(n)
                    {
                        return Err("duplicate constant".into());
                    }
                    let mut all = (*self.env.constants).clone();
                    all.extend(self.constants.clone());
                    let v = constant_value(t, e, self.env.types, &all, self.env.disabled_features)?;
                    self.constants.insert(n.clone(), v);
                    false
                }
                Stmt::Loop(init, condition, post, body, kind) => {
                    let names = self.names.clone();
                    let constants = self.constants.clone();
                    if self.block(init)? {
                        return Err("loop initializer must not terminate".into());
                    }
                    let entry = self.emit(Op::LoopEnter)?;
                    require(self.expr(condition)?, Type::Bool)?;
                    let exit = self.emit(Op::JumpFalse(0))?;
                    self.control.push(Control {
                        breaks: vec![],
                        continues: Some(vec![]),
                        local_floor: self.locals.len(),
                    });
                    work.push(Work::LoopEnd {
                        names,
                        constants,
                        post,
                        entry,
                        exit,
                        kind: *kind,
                    });
                    work.push(Work::Scoped(body));
                    continue;
                }
                #[cfg(feature = "without-loop-range")]
                Stmt::Range(..) => {
                    return Err("feature disabled by compiler profile: loop.range".into())
                }
                #[cfg(not(feature = "without-loop-range"))]
                Stmt::Range(ns, e, body) => {
                    let t = self.expr(e)?.ok_or("void range source")?;
                    let (key, value) = match &t {
                        Type::Array(_, v) | Type::Slice(v) => (Type::Int, (**v).clone()),
                        Type::Map(k, v) => ((**k).clone(), (**v).clone()),
                        _ => return Err("range requires array, slice or map".into()),
                    };
                    // Evaluate the source once; the counter and snapshot are compiler-only locals.
                    let source_type = t.clone();
                    let source = self.temp(t)?;
                    self.emit(Op::StoreLocal(source))?;
                    let index = self.temp(Type::Int)?;
                    self.emit(Op::Const(Value::Int(0)))?;
                    self.emit(Op::StoreLocal(index))?;
                    let names = self.names.clone();
                    let constants = self.constants.clone();
                    let mut slots = vec![];
                    for (i, (n, declared)) in ns.iter().enumerate() {
                        let ty = if i == 0 { key.clone() } else { value.clone() };
                        require(
                            Some(ty.clone()),
                            resolve_type(declared, self.env.types, &mut vec![])?,
                        )?;
                        if n == "_" {
                            continue;
                        }
                        if self.local_nsi_functions.contains_key(n)
                            || self.local_nsi_events.contains_key(n)
                            || self.names.contains_key(n)
                            || self.constants.contains_key(n)
                            || self.env.constants.contains_key(n)
                            || self.env.states.contains_key(n)
                            || self.env.computed.contains_key(n)
                        {
                            return Err("range variable shadows existing name".into());
                        }
                        let slot = self.temp(self.instance_local_type(n, &ty))?;
                        self.prepare_nested_instances(slot, n, &ty)?;
                        self.names.insert(n.clone(), (slot, ty));
                        slots.push((i, slot));
                    }
                    let entry = self.emit(Op::LoopEnter)?;
                    self.emit(Op::LoadLocal(index))?;
                    self.emit(Op::LoadLocal(source))?;
                    self.emit(Op::Len)?;
                    self.emit(Op::Lt(Type::Int))?;
                    let exit = self.emit(Op::JumpFalse(0))?;
                    for (which, slot) in slots {
                        self.emit(Op::LoadLocal(source))?;
                        self.emit(Op::LoadLocal(index))?;
                        self.emit(if which == 0 {
                            Op::RangeKey
                        } else {
                            Op::RangeValue
                        })?;
                        self.store_local_value(slot)?;
                    }
                    self.control.push(Control {
                        breaks: vec![],
                        continues: Some(vec![]),
                        local_floor: self.locals.len(),
                    });
                    work.push(Work::RangeEnd {
                        names,
                        constants,
                        source,
                        source_type,
                        index,
                        entry,
                        exit,
                    });
                    work.push(Work::Scoped(body));
                    continue;
                }
                Stmt::Switch(e, cases, default) => {
                    let ty = self.expr(e)?.ok_or("void switch value")?;
                    let slot = self.temp(ty.clone())?;
                    self.emit(Op::StoreLocal(slot))?;
                    self.control.push(Control {
                        breaks: vec![],
                        continues: None,
                        local_floor: self.locals.len(),
                    });
                    work.push(Work::SwitchNext(SwitchState {
                        at: *at,
                        ty,
                        slot,
                        cases,
                        default,
                        ends: vec![],
                        terminal: true,
                    }));
                    continue;
                }
                Stmt::MultiLet(_, e) | Stmt::MultiSet(_, e) => {
                    #[allow(clippy::type_complexity)]
                    let (ns, declared): (
                        Vec<&String>,
                        Option<&[(String, Type)]>,
                    ) = match s {
                        Stmt::MultiLet(ns, _) => (ns.iter().map(|(n, _)| n).collect(), Some(ns)),
                        Stmt::MultiSet(ns, _) => (ns.iter().collect(), None),
                        _ => unreachable!(),
                    };
                    let declare = declared.is_some();
                    if declare && ns.iter().all(|n| *n == "_") {
                        return Err("declaration requires a named variable".into());
                    }
                    let t = self.expr(e)?.ok_or("void tuple initializer")?;
                    let Type::Tuple(ts) = &t else {
                        return Err("multiple assignment requires tuple".into());
                    };
                    if ns.len() != ts.len() {
                        return Err("tuple assignment arity".into());
                    }
                    let mut seen = BTreeSet::new();
                    let slot = self.temp(t.clone())?;
                    self.emit(Op::StoreLocal(slot))?;
                    for (i, (n, t)) in ns.into_iter().zip(ts.iter()).enumerate() {
                        if let Some(declared) = declared {
                            require(
                                Some(t.clone()),
                                resolve_local_type(&declared[i].1, self.env.types)?,
                            )?;
                        }
                        if n == "_" {
                            continue;
                        }
                        if !seen.insert(n) {
                            return Err("duplicate assignment target".into());
                        }
                        let op = if declare {
                            if self.local_nsi_functions.contains_key(n)
                                || self.local_nsi_events.contains_key(n)
                                || self.names.contains_key(n)
                                || self.constants.contains_key(n)
                                || self.env.constants.contains_key(n)
                                || self.env.states.contains_key(n)
                                || self.env.computed.contains_key(n)
                            {
                                return Err(format!("duplicate variable {n}"));
                            }
                            let l = self.temp(self.instance_local_type(n, t))?;
                            self.prepare_nested_instances(l, n, t)?;
                            self.names.insert(n.clone(), (l, t.clone()));
                            Op::StoreLocal(l)
                        } else if let Some((l, ty)) = self.names.get(n) {
                            require(Some(t.clone()), ty.clone())?;
                            Op::StoreLocal(*l)
                        } else if let Some((l, ty)) = self.env.states.get(n) {
                            if self.env.readonly.contains(n) {
                                return Err("props are read-only".into());
                            }
                            require(Some(t.clone()), ty.clone())?;
                            Op::StoreState(*l)
                        } else {
                            return Err(format!("unknown variable {n}"));
                        };
                        self.emit(Op::LoadLocal(slot))?;
                        self.emit(Op::Field(i as u64))?;
                        if let Op::StoreLocal(slot) = op {
                            self.store_local_value(slot)?;
                        } else {
                            self.emit(op)?;
                        }
                    }
                    self.release_temp(slot, &t)?;
                    false
                }
                Stmt::Defer(e) => {
                    match e {
                        Expr::Call(alias, name, args) => {
                            self.call_expr(alias, name, args, false, true)?
                        }
                        Expr::Method(receiver, name, args) => {
                            self.method_call(receiver, name, args, false, true)?
                        }
                        _ => return Err("defer requires a function call".into()),
                    };
                    false
                }
                Stmt::Let(n, declared, e) => {
                    if self.local_nsi_functions.contains_key(n)
                        || self.local_nsi_events.contains_key(n)
                        || self.names.contains_key(n)
                        || self.constants.contains_key(n)
                        || self.env.constants.contains_key(n)
                        || self.env.states.contains_key(n)
                        || self.env.computed.contains_key(n)
                    {
                        return Err(format!("duplicate variable {n}"));
                    }
                    let t = resolve_local_type(declared, self.env.types)?;
                    if let Some(e) = e {
                        if let Some(value) = direct_float_literal(e, &t) {
                            self.emit(Op::Const(value?))?;
                        } else if let Expr::Val(Value::Int(n)) = e {
                            if matches!(t, Type::Byte | Type::Float64 | Type::Float(_)) {
                                self.emit(Op::Const(data_ops::convert(Value::Int(*n), &t)?))?;
                            } else {
                                require(self.expr(e)?, t.clone())?;
                            }
                        } else {
                            require(self.expr(e)?, t.clone())?;
                        }
                    } else {
                        if matches!(t, Type::Reference(_)) {
                            return Err("subscription references require an initializer".into());
                        }
                        let value = Value::try_zero(t.clone())?;
                        value.validate()?;
                        self.emit(Op::Const(value))?;
                    }
                    let i = self.locals.len() as u64;
                    self.locals.push(self.instance_local_type(n, &t));
                    self.prepare_nested_instances(i, n, &t)?;
                    self.names.insert(n.clone(), (i, t));
                    self.store_local_value(i)?;
                    false
                }
                Stmt::Set(n, e) if self.assign_in_place(&Expr::Name(n.clone()), e)? => false,
                Stmt::Set(n, e) => {
                    let (op, t) = if let Some((i, t)) = self.names.get(n).cloned() {
                        (Op::StoreLocal(i), t)
                    } else if let Some((i, t)) = self.env.states.get(n).cloned() {
                        if self.env.readonly.contains(n) {
                            return Err("props are read-only".into());
                        }
                        (Op::StoreState(i), t)
                    } else {
                        return Err(format!("unknown variable {n}"));
                    };
                    if let Some(value) = direct_float_literal(e, &t) {
                        self.emit(Op::Const(value?))?;
                    } else {
                        require(self.expr(e)?, t)?;
                    }
                    if let Op::StoreLocal(slot) = op {
                        self.store_local_value(slot)?;
                    } else {
                        self.emit(op)?;
                    }
                    false
                }
                Stmt::Assign(a, b) => {
                    self.assign(a, b)?;
                    false
                }
                Stmt::Eval(e) => {
                    if self.expr(e)?.is_some() {
                        self.emit(Op::Pop)?;
                    }
                    false
                }
                Stmt::Return(e) => {
                    let actual = match e {
                        Some(e) => {
                            if let Some(value) = self
                                .result
                                .as_ref()
                                .and_then(|ty| direct_float_literal(e, ty))
                            {
                                let value = value?;
                                let ty = value.ty();
                                self.emit(Op::Const(value))?;
                                Some(ty)
                            } else {
                                Some(self.expr(e)?.ok_or("void return expression")?)
                            }
                        }
                        None => None,
                    };
                    if actual != self.result {
                        return Err("return type mismatch".into());
                    }
                    self.emit(Op::Return)?;
                    true
                }
                Stmt::If(branches, otherwise) => {
                    work.push(Work::If(branches, otherwise));
                    continue;
                }
            };
        }
        Ok(terminal)
    }
}

/// Maps the built-in function name `n` (`&str`) to its bytecode operation.
///
/// Returns the operation and the number of arguments; unknown names return `None`.
fn builtin(n: &str) -> Option<(Op, usize)> {
    Some(match n {
        "error" => (Op::ErrorNew, 1),
        "errorMessage" => (Op::ErrorMessage, 1),
        "len" => (Op::Len, 1),
        "append" => (Op::Append, 2),
        "set" => (Op::SetIndex, 3),
        "remove" => (Op::RemoveKey, 2),
        "isSome" => (Op::IsSome, 1),
        "unwrapOr" => (Op::UnwrapOr, 2),
        "unwrap" => (Op::Unwrap, 1),
        "slice" => (Op::Slice, 3),
        _ => return None,
    })
}

/// Finds field `n` (`&str`) in struct type `t` (`&Type`).
///
/// Returns `Result<u64>` containing the zero-based field index, or an error for a non-struct
/// type or unknown field.
fn field_index(t: &Type, n: &str) -> Result<u64> {
    if let Type::Struct(_, f) = t {
        f.iter()
            .position(|(name, _)| name == n)
            .map(|i| i as u64)
            .ok_or_else(|| format!("unknown field {n}"))
    } else {
        Err("expected struct".into())
    }
}

/// Resolves the type written before a named-field literal to a concrete struct.
///
/// Returns `Result<Type>`; generic structs need their type arguments, and interface names
/// are rejected.
fn record_type(ty: &Type, types: &BTreeMap<String, Type>) -> Result<Type> {
    let resolved = match ty {
        Type::Struct(name, args) if args.is_empty() => {
            let declared = types.get(name).ok_or("unknown struct")?;
            if type_exports::is_template(declared) {
                return Err("generic type requires arguments".into());
            }
            declared.clone()
        }
        _ => resolve_type(ty, types, &mut vec![])?,
    };
    if interface_variants(&resolved).is_some() {
        return Err("use explicit interface conversion".into());
    }
    Ok(resolved)
}

/// Reports whether a value of type `ty` can contain a byte slice.
fn holds_byte_slice(ty: &Type) -> bool {
    let mut pending = vec![ty];
    while let Some(ty) = pending.pop() {
        match ty {
            Type::Slice(e) if **e == Type::Byte => return true,
            Type::Slice(e) | Type::Array(_, e) | Type::Optional(e) => pending.push(e),
            Type::Map(k, v) => pending.extend([k.as_ref(), v.as_ref()]),
            Type::Tuple(items) => pending.extend(items.iter()),
            Type::Struct(_, fields) => pending.extend(fields.iter().map(|(_, t)| t)),
            _ => {}
        }
    }
    false
}

/// Borrows initializer expressions in field layout order, avoiding recursive AST cloning.
fn ordered_field_refs<'a>(t: &Type, fields: &'a [(String, Expr)]) -> Result<Vec<&'a Expr>> {
    let Type::Struct(_, f) = t else {
        return Err("expected struct".into());
    };
    if fields.len() != f.len() {
        return Err("all struct fields required".into());
    }
    let mut out = Vec::new();
    for (n, _) in f.iter() {
        let mut found = fields.iter().filter(|(k, _)| k == n);
        let expr = found.next().ok_or_else(|| format!("missing field {n}"))?;
        if found.next().is_some() {
            return Err("duplicate field".into());
        }
        out.push(&expr.1);
    }
    Ok(out)
}

/// The exact expected element types used by the existing aggregate literal coercion.
fn aggregate_expected(t: &Type, count: usize) -> Vec<Option<&Type>> {
    match t {
        Type::Slice(e) | Type::Array(_, e) => vec![Some(e.as_ref()); count],
        Type::Tuple(ts) => ts.iter().map(Some).collect(),
        Type::Struct(_, fs) => fs.iter().map(|(_, t)| Some(t)).collect(),
        Type::Map(k, v) => (0..count)
            .map(|i| Some(if i % 2 == 0 { k.as_ref() } else { v.as_ref() }))
            .collect(),
        _ => vec![],
    }
}

/// Resolves named and aggregate types in post-order, using an explicit worklist and an
/// active-name path to reject recursive declarations. Generic template normalization retains
/// its existing substitution and identity rules. A type that expands to more than 1000000
/// parts is rejected: structs that contain each other several times double its size
/// with every level.
fn resolve_type(t: &Type, types: &BTreeMap<String, Type>, path: &mut Vec<String>) -> Result<Type> {
    resolve_type_impl(t, types, path, false)
}

fn resolve_local_type(t: &Type, types: &BTreeMap<String, Type>) -> Result<Type> {
    match t {
        Type::Reference(ReferenceType::HostSubscription | ReferenceType::NsiSubscription) => {
            Ok(t.clone())
        }
        _ => resolve_type(t, types, &mut vec![]),
    }
}

// The assembly frontend can name existing execution-reference types; NX source
// only names the two existing subscription handles as explicitly typed locals.
fn resolve_type_impl(
    t: &Type,
    types: &BTreeMap<String, Type>,
    path: &mut Vec<String>,
    assembly: bool,
) -> Result<Type> {
    enum Step<'a> {
        Visit(&'a Type),
        Tuple(usize),
        Array(u64),
        Slice,
        Map,
        Optional,
        Struct(String, Vec<String>),
        Generic(String, usize),
        Callable(bool, usize, bool),
    }
    let mut pending = vec![Step::Visit(t)];
    let mut output = Vec::<Type>::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Visit(ty) => {
                match ty {
                    Type::Reference(ReferenceType::Callable {
                        asynchronous,
                        signature,
                    }) if assembly => {
                        pending.push(Step::Callable(
                            *asynchronous,
                            signature.args.len(),
                            signature.result.is_some(),
                        ));
                        pending.extend(signature.result.iter().map(Step::Visit));
                        pending.extend(signature.args.iter().rev().map(Step::Visit));
                    }
                    Type::Reference(
                        ReferenceType::TcpConnection
                        | ReferenceType::UdpSocket
                        | ReferenceType::TlsConnection
                        | ReferenceType::WebSocketConnection
                        | ReferenceType::SshConnection
                        | ReferenceType::SshChannel
                        | ReferenceType::WebRtcPeerConnection
                        | ReferenceType::WebRtcDataChannel
                        | ReferenceType::Process,
                    ) => output.push(ty.clone()),
                    Type::Reference(_) if assembly => output.push(ty.clone()),
                    Type::Reference(_) => return Err(
                        "execution reference types are not yet supported by the source compiler"
                            .into(),
                    ),
                    Type::Int
                    | Type::Byte
                    | Type::Float64
                    | Type::Float(_)
                    | Type::Bool
                    | Type::String
                    | Type::Error
                    | Type::Enum(..) => {
                        output.push(ty.clone());
                    }
                    Type::Tuple(ts) => {
                        pending.push(Step::Tuple(ts.len()));
                        pending.extend(ts.iter().rev().map(Step::Visit));
                    }
                    Type::Array(len, elem) => {
                        pending.push(Step::Array(*len));
                        pending.push(Step::Visit(elem));
                    }
                    Type::Slice(elem) => {
                        pending.push(Step::Slice);
                        pending.push(Step::Visit(elem));
                    }
                    Type::Map(key, value) => {
                        pending.push(Step::Map);
                        pending.push(Step::Visit(value));
                        pending.push(Step::Visit(key));
                    }
                    Type::Optional(elem) => {
                        pending.push(Step::Optional);
                        pending.push(Step::Visit(elem));
                    }
                    Type::Struct(name, fields) => {
                        if fields
                            .first()
                            .is_some_and(|(key, _)| key.starts_with("_nexa_arg_"))
                        {
                            pending.push(Step::Generic(name.clone(), fields.len()));
                            pending.extend(fields.iter().rev().map(|(_, ty)| Step::Visit(ty)));
                        } else if type_exports::internal(name) {
                            if type_exports::is_template(ty) {
                                return Err("generic type requires arguments".into());
                            }
                            output.push(ty.clone());
                        } else {
                            if path.contains(name) {
                                return Err("recursive structs are not supported".into());
                            }
                            let declared = types
                                .get(name)
                                .ok_or_else(|| format!("unknown type {name}"))?;
                            if matches!(
                                declared,
                                Type::Enum(..)
                                    | Type::Reference(
                                        ReferenceType::TcpConnection
                                            | ReferenceType::UdpSocket
                                            | ReferenceType::TlsConnection
                                            | ReferenceType::WebSocketConnection
                                            | ReferenceType::SshConnection
                                            | ReferenceType::SshChannel
                                            | ReferenceType::WebRtcPeerConnection
                                            | ReferenceType::WebRtcDataChannel
                                            | ReferenceType::Process
                                    )
                            ) || (assembly && matches!(declared, Type::Reference(_)))
                            {
                                output.push(declared.clone());
                                continue;
                            }
                            let Type::Struct(declared_name, declared_fields) = declared else {
                                return Err("invalid struct declaration".into());
                            };
                            if type_exports::is_template(declared) {
                                return Err("generic type requires arguments".into());
                            }
                            if name.contains('.') {
                                output.push(declared.clone());
                            } else {
                                path.push(name.clone());
                                pending.push(Step::Struct(
                                    declared_name.clone(),
                                    declared_fields
                                        .iter()
                                        .map(|(field, _)| field.clone())
                                        .collect(),
                                ));
                                pending.extend(
                                    declared_fields.iter().rev().map(|(_, ty)| Step::Visit(ty)),
                                );
                            }
                        }
                    }
                }
            }
            Step::Tuple(len) => {
                let begin = output.len().checked_sub(len).ok_or("type stack")?;
                let fields = output.split_off(begin);
                output.push(Type::Tuple(fields.into()));
            }
            Step::Array(count) => {
                let ty = output.pop().ok_or("type stack")?;
                output.push(Type::Array(count, Arc::new(ty)));
            }
            Step::Slice => {
                let ty = output.pop().ok_or("type stack")?;
                output.push(Type::Slice(Arc::new(ty)));
            }
            Step::Map => {
                let value = output.pop().ok_or("type stack")?;
                let key = output.pop().ok_or("type stack")?;
                output.push(Type::Map(Arc::new(key), Arc::new(value)));
            }
            Step::Optional => {
                let ty = output.pop().ok_or("type stack")?;
                output.push(Type::Optional(Arc::new(ty)));
            }
            Step::Struct(name, names) => {
                let begin = output.len().checked_sub(names.len()).ok_or("type stack")?;
                let fields = names
                    .into_iter()
                    .zip(output.split_off(begin))
                    .collect::<Vec<_>>();
                path.pop();
                output.push(checked_size(Type::Struct(name, fields.into()))?);
            }
            Step::Callable(asynchronous, len, has_result) => {
                let result = if has_result {
                    Some(output.pop().ok_or("callable result type stack")?)
                } else {
                    None
                };
                let begin = output
                    .len()
                    .checked_sub(len)
                    .ok_or("callable argument type stack")?;
                let args = output.split_off(begin);
                output.push(Type::Reference(ReferenceType::Callable {
                    asynchronous,
                    signature: Arc::new(Signature { args, result }),
                }));
            }
            Step::Generic(name, len) => {
                let begin = output.len().checked_sub(len).ok_or("type stack")?;
                let args = output.split_off(begin);
                if path.contains(&name) {
                    return Err("recursive generic type".into());
                }
                let raw = types
                    .get(&name)
                    .ok_or_else(|| format!("unknown generic type {name}"))?;
                path.push(name.clone());
                let normalized = type_exports::normalize(raw, types, &mut |ty, types| {
                    resolve_type(ty, types, path)
                })?;
                path.pop();
                output.push(checked_size(type_exports::instantiate(&normalized, args)?)?);
            }
        }
    }
    let resolved = output.pop().ok_or("type stack")?;
    resolved.validate()?;
    Ok(resolved)
}

/** Rejects a struct type that expands to too many parts. */
fn checked_size(ty: Type) -> Result<Type> {
    if exceeds_type_limit(&ty, usize::MAX) {
        return Err("type is too large: more than 1000000 nested parts".into());
    }
    Ok(ty)
}

/// Maps language type name `name` (`&str`) to `Option<Type>` for int, byte or float64.
///
/// Returns `None` for other names.
fn direct_float_literal(expr: &Expr, ty: &Type) -> Option<Result<Value>> {
    if !matches!(ty, Type::Float(_)) {
        return None;
    }
    match expr {
        Expr::FloatLiteral(text) => Some(nexa::float::parse(ty, text)),
        Expr::Unary("-", child) => match child.as_ref() {
            Expr::FloatLiteral(text) => Some(nexa::float::parse(ty, &format!("-{text}"))),
            _ => None,
        },
        _ => None,
    }
}
fn is_direct_float_literal(expr: &Expr, ty: &Type) -> bool {
    matches!(ty, Type::Float(_))
        && (matches!(expr, Expr::FloatLiteral(_))
            || matches!(expr, Expr::Unary("-", child) if matches!(child.as_ref(), Expr::FloatLiteral(_))))
}

fn numeric_type(name: &str) -> Option<Type> {
    match name {
        "int" => Some(Type::Int),
        "byte" => Some(Type::Byte),
        "float64" => Some(Type::Float64),
        _ => FloatWidth::named(name).map(Type::Float),
    }
}

/// Derives a deterministic internal method symbol (`String`) from nominal receiver name `ty`
/// (`&str`) and method `name` (`&str`).
fn method_name(ty: &str, name: &str) -> String {
    format!("_nexa_method_{}", Id::symbol(ty, name))
}

/// Evaluates constant initializer `e` (`&Expr`) with optional declared type `t`
/// (`&Option<Type>`), type table `types` (`&BTreeMap<String, Type>`) and known constants `cs`
/// (`&BTreeMap<String, Value>`).
///
/// Returns `Result<Value>` with validated value, allowing supported integer conversions.
/// Rejects invalid expressions, types, conversions and type mismatches.
fn enum_member(types: &BTreeMap<String, Type>, name: &str) -> Option<Value> {
    let (owner, member) = name.rsplit_once('.')?;
    let ty = types.get(owner)?;
    let Type::Enum(_, _, members) = ty else {
        return None;
    };
    let number = members.iter().find(|(n, _)| n == member)?.1;
    Some(Value::Enum(ty.clone(), number))
}

fn constant_value(
    t: &Option<Type>,
    e: &Expr,
    types: &BTreeMap<String, Type>,
    cs: &BTreeMap<String, Value>,
    disabled: &[String],
) -> Result<Value> {
    // A directly coerced integer literal denotes its declared byte/float64
    // type, not a separate guest int value.
    let literal_profile = if matches!(e, Expr::Val(Value::Int(_)))
        && matches!(
            t.as_ref(),
            Some(Type::Byte | Type::Float64 | Type::Float(_))
        ) {
        &[][..]
    } else {
        disabled
    };
    let mut v = if let Some(value) = t.as_ref().and_then(|ty| direct_float_literal(e, ty)) {
        value?
    } else {
        literal(e, types, cs, literal_profile)?
    };
    if let Some(t) = t {
        let t = resolve_type(t, types, &mut vec![])?;
        if v.ty() != t {
            if v.ty() == Type::Int && matches!(t, Type::Byte | Type::Float64 | Type::Float(_)) {
                v = data_ops::convert(v, &t)?;
            } else {
                return Err("constant type mismatch".into());
            }
        }
    }
    v.validate()?;
    if !disabled.is_empty() {
        features::require_profile_type(disabled, &v.ty())?;
    }
    Ok(v)
}

/// Evaluates expression `e` (`&Expr`) against `types` (`&BTreeMap<String, Type>`) and preceding
/// constants `cs` (`&BTreeMap<String, Value>`).
///
/// Returns `Result<Value>` for supported literal expressions, arithmetic, short-circuit logic
/// and aggregate construction. Rejects nonconstant expressions, unknown names, incompatible
/// operands and invalid values; propagates arithmetic and conversion errors. Does not execute
/// host calls.
fn literal(
    e: &Expr,
    types: &BTreeMap<String, Type>,
    cs: &BTreeMap<String, Value>,
    disabled: &[String],
) -> Result<Value> {
    enum Step<'a> {
        Eval(&'a Expr),
        EvalExpected(&'a Expr, Option<Type>),
        Convert(Type),
        BinaryLeft(&'static str, &'a Expr),
        BinaryRight(&'static str, Value),
        Skipped(Value),
        Unary(&'static str),
        Make(Type, usize),
        Error,
        Some,
        Interface(Type, Vec<Type>),
        Tuple(usize),
    }

    // Preserve the aggregate's literal-only integer coercion without cloning
    // entire expression trees (which can itself recurse through a deep AST).
    fn aggregate<'a>(pending: &mut Vec<Step<'a>>, ty: Type, args: &'a [Expr]) {
        let expected: Vec<Option<Type>> = aggregate_expected(&ty, args.len())
            .into_iter()
            .map(|ty| ty.cloned())
            .collect();
        pending.push(Step::Make(ty, args.len()));
        for (i, expr) in args.iter().enumerate().rev() {
            pending.push(Step::EvalExpected(expr, expected.get(i).cloned().flatten()));
        }
    }

    // In an operand that short-circuiting skips, only types are checked: its
    // arithmetic runs on ones, so that `false && 1 / 0 > 0` stays valid.
    fn one(value: Value) -> Value {
        data_ops::convert(Value::Int(1), &value.ty()).unwrap_or(value)
    }

    let mut skipped = 0usize;
    let mut pending = vec![Step::Eval(e)];
    let mut results = Vec::<Value>::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::EvalExpected(expr, expected) => {
                if let Some(value) = expected
                    .as_ref()
                    .and_then(|ty| direct_float_literal(expr, ty))
                {
                    features::require_profile_type(disabled, expected.as_ref().unwrap())?;
                    results.push(value?);
                    continue;
                }
                if let (Expr::Val(Value::Int(n)), Some(ty)) = (expr, expected) {
                    if matches!(ty, Type::Byte | Type::Float64 | Type::Float(_)) {
                        features::require_profile_type(disabled, &ty)?;
                        results.push(data_ops::convert(Value::Int(*n), &ty)?);
                        continue;
                    }
                }
                pending.push(Step::Eval(expr));
            }
            Step::Eval(expr) => match expr {
                Expr::Name(n) => results.push(
                    cs.get(n)
                        .cloned()
                        .or_else(|| enum_member(types, n))
                        .ok_or_else(|| format!("unknown constant {n}"))?,
                ),
                Expr::Val(v) => results.push(v.clone()),
                Expr::FloatLiteral(text) => {
                    results.push(Value::float(text.parse().map_err(|_| "invalid float64")?)?)
                }
                Expr::Binary(op, left, right) => {
                    pending.push(Step::BinaryLeft(op, right));
                    pending.push(Step::Eval(left));
                }
                Expr::Unary(op, child) if matches!(*op, "!" | "-") => {
                    pending.push(Step::Unary(op));
                    pending.push(Step::Eval(child));
                }
                Expr::Tuple(args) => {
                    pending.push(Step::Tuple(args.len()));
                    for arg in args.iter().rev() {
                        pending.push(Step::Eval(arg));
                    }
                }
                Expr::GenericCall(n, ts, args)
                    if types.get(n).is_some_and(type_exports::is_template) =>
                {
                    let ty = resolve_type(
                        &type_exports::application(n.clone(), ts.clone()),
                        types,
                        &mut vec![],
                    )?;
                    aggregate(&mut pending, ty, args);
                }
                Expr::Aggregate(ty, args) => {
                    let ty = resolve_type(ty, types, &mut vec![])?;
                    aggregate(&mut pending, ty, args);
                }
                Expr::Record(ty, fields) => {
                    let ty = record_type(ty, types)?;
                    let args = ordered_field_refs(&ty, fields)?;
                    pending.push(Step::Make(ty, args.len()));
                    for expr in args.into_iter().rev() {
                        pending.push(Step::Eval(expr));
                    }
                }
                Expr::None(ty) => results.push(Value::make(
                    Type::Optional(Arc::new(resolve_type(ty, types, &mut vec![])?)),
                    vec![],
                )?),
                Expr::Call(qualifier, n, args) => {
                    if qualifier.is_none() && numeric_type(n).is_some() && args.len() == 1 {
                        let t = numeric_type(n).unwrap();
                        if let Some(value) = direct_float_literal(&args[0], &t) {
                            features::require_profile_type(disabled, &t)?;
                            results.push(value?);
                        } else {
                            pending.push(Step::Convert(t));
                            pending.push(Step::Eval(&args[0]));
                        }
                    } else if qualifier.is_none() && n == "error" && args.len() == 1 {
                        pending.push(Step::Error);
                        pending.push(Step::Eval(&args[0]));
                    } else if qualifier.is_none() && n == "some" && args.len() == 1 {
                        pending.push(Step::Some);
                        pending.push(Step::Eval(&args[0]));
                    } else {
                        let name = match qualifier {
                            Some(prefix) => format!("{prefix}.{n}"),
                            None => n.clone(),
                        };
                        let ty = types
                            .get(&name)
                            .ok_or("module/Main state initializer must be a typed literal")?;
                        if type_exports::is_template(ty) {
                            return Err("generic type requires arguments".into());
                        }
                        if matches!(ty, Type::Enum(..)) {
                            if args.len() != 1 {
                                return Err("enum conversion requires one value".into());
                            }
                            pending.push(Step::Convert(ty.clone()));
                            pending.push(Step::Eval(&args[0]));
                        } else if let Some(variants) = interface_variants(ty) {
                            if args.len() != 1 {
                                return Err("interface conversion requires one value".into());
                            }
                            pending.push(Step::Interface(ty.clone(), variants));
                            pending.push(Step::Eval(&args[0]));
                        } else {
                            aggregate(&mut pending, ty.clone(), args);
                        }
                    }
                }
                _ => return Err("module/Main state initializer must be a typed literal".into()),
            },
            Step::Convert(ty) => {
                let value = results.pop().ok_or("constant value stack")?;
                if (matches!(&ty, Type::Enum(..)) || matches!(&value, Value::Enum(..)))
                    && !data_ops::can_convert(&value.ty(), &ty)
                {
                    return Err("invalid enum conversion".into());
                }
                results.push(match data_ops::convert(value.clone(), &ty) {
                    // A skipped operand may convert a value that is out of range.
                    Err(_) if skipped > 0 && data_ops::can_convert(&value.ty(), &ty) => {
                        Value::try_zero(ty)?
                    }
                    result => result?,
                });
            }
            Step::BinaryLeft(op, right) => {
                let left = results.pop().ok_or("constant value stack")?;
                if (op == "&&" && left == Value::Bool(false))
                    || (op == "||" && left == Value::Bool(true))
                {
                    skipped += 1;
                    pending.push(Step::Skipped(left));
                    pending.push(Step::Eval(right));
                } else {
                    pending.push(Step::BinaryRight(op, left));
                    pending.push(Step::Eval(right));
                }
            }
            Step::BinaryRight(op, left) => {
                let right = results.pop().ok_or("constant value stack")?;
                if left.ty() != right.ty() {
                    return Err("constant operand mismatch".into());
                }
                let value = match op {
                    "==" => Value::Bool(left == right),
                    "!=" => Value::Bool(left != right),
                    "&&" | "||" => {
                        if let (Value::Bool(a), Value::Bool(b)) = (left, right) {
                            Value::Bool(if op == "&&" { a && b } else { a || b })
                        } else {
                            return Err("boolean operands required".into());
                        }
                    }
                    _ => {
                        let opcode = match op {
                            "+" => Op::Add(left.ty()),
                            "-" => Op::Sub(left.ty()),
                            "*" => Op::Mul(left.ty()),
                            "/" => Op::Div(left.ty()),
                            "%" => Op::Rem(left.ty()),
                            "<" | ">=" => Op::Lt(left.ty()),
                            "<=" | ">" => Op::Le(left.ty()),
                            _ => return Err("constant operator".into()),
                        };
                        let (left, right) = if skipped > 0 {
                            (one(left), one(right))
                        } else {
                            (left, right)
                        };
                        let value = data_ops::numeric_binary(&opcode, left, right)?;
                        if matches!(op, ">" | ">=") {
                            if let Value::Bool(v) = value {
                                Value::Bool(!v)
                            } else {
                                value
                            }
                        } else {
                            value
                        }
                    }
                };
                results.push(value);
            }
            Step::Skipped(left) => {
                let right = results.pop().ok_or("constant value stack")?;
                if left.ty() != right.ty() {
                    return Err("constant operand mismatch".into());
                }
                skipped -= 1;
                results.push(left);
            }
            Step::Unary(op) => {
                let mut value = results.pop().ok_or("constant value stack")?;
                if skipped > 0 && op == "-" {
                    value = one(value);
                }
                results.push(match op {
                    "-" => data_ops::negate(value)?,
                    "!" => {
                        if let Value::Bool(value) = value {
                            Value::Bool(!value)
                        } else {
                            return Err("expected bool".into());
                        }
                    }
                    _ => unreachable!(),
                });
            }
            Step::Make(ty, count) => {
                let start = results
                    .len()
                    .checked_sub(count)
                    .ok_or("constant value stack")?;
                let values = results.split_off(start);
                results.push(if skipped > 0 && matches!(ty, Type::Map(..)) {
                    // Skipped arithmetic runs on ones, so keys can collide here that
                    // differ when computed: check the types of each pair on its own.
                    for pair in values.chunks(2) {
                        Value::make(ty.clone(), pair.to_vec())?;
                    }
                    Value::make(ty, vec![])?
                } else {
                    Value::make(ty, values)?
                });
            }
            Step::Tuple(count) => {
                let start = results
                    .len()
                    .checked_sub(count)
                    .ok_or("constant value stack")?;
                let values = results.split_off(start);
                let ty = Type::Tuple(values.iter().map(Value::ty).collect::<Vec<_>>().into());
                results.push(Value::make(ty, values)?);
            }
            Step::Error => {
                let Value::String(message) = results.pop().ok_or("constant value stack")? else {
                    return Err("expected error message".into());
                };
                results.push(Value::Error(Some(message)));
            }
            Step::Some => {
                let value = results.pop().ok_or("constant value stack")?;
                results.push(Value::make(
                    Type::Optional(Arc::new(value.ty())),
                    vec![value],
                )?);
            }
            Step::Interface(ty, variants) => {
                let value = results.pop().ok_or("constant value stack")?;
                let index = variants
                    .iter()
                    .position(|v| v == &value.ty())
                    .ok_or("value does not implement interface")?;
                let mut fields = vec![Value::Int(index as i64)];
                for (i, variant) in variants.into_iter().enumerate() {
                    fields.push(Value::make(
                        Type::Optional(Arc::new(variant)),
                        if i == index {
                            vec![value.clone()]
                        } else {
                            vec![]
                        },
                    )?);
                }
                results.push(Value::make(ty, fields)?);
            }
        }
        if !disabled.is_empty() {
            if let Some(value) = results.last() {
                features::require_profile_type(disabled, &value.ty())?;
            }
        }
    }
    if results.len() != 1 {
        return Err("constant value stack".into());
    }
    results.pop().ok_or_else(|| "constant value stack".into())
}

/// Resolves declaration `d` (`&Decl`) against `types` (`&BTreeMap<String, Type>`).
///
/// Returns `Result<Signature>` with parameter types in declaration order and an optional result
/// type. Propagates type-resolution errors.
fn signature(d: &Decl, types: &BTreeMap<String, Type>) -> Result<Signature> {
    let resolve = |t| resolve_type(t, types, &mut vec![]).map_err(|error| d.at.locate(error));
    Ok(Signature {
        args: d
            .params
            .iter()
            .map(|(_, t)| resolve(t))
            .collect::<Result<_>>()?,
        result: d.result.as_ref().map(resolve).transpose()?,
    })
}

/// Builds the initial value for state declaration `s` (`&StateDecl`) using `types`
/// (`&BTreeMap<String, Type>`) and `cs` (`&BTreeMap<String, Value>`). If `scoped` (`bool`) is
/// true, uses a typed zero value instead of evaluating the initializer.
///
/// Returns `Result<Value>`; rejects invalid types, initializers or mismatched values.
fn declared_state(
    s: &StateDecl,
    types: &BTreeMap<String, Type>,
    cs: &BTreeMap<String, Value>,
    scoped: bool,
    disabled: &[String],
) -> Result<Value> {
    state_value(s, types, cs, scoped, disabled).map_err(|error| s.at.locate(error))
}
/// The work of `declared_state`.
fn state_value(
    s: &StateDecl,
    types: &BTreeMap<String, Type>,
    cs: &BTreeMap<String, Value>,
    scoped: bool,
    disabled: &[String],
) -> Result<Value> {
    let t = resolve_type(&s.ty, types, &mut vec![])?;
    let v = if scoped {
        Value::try_zero(t.clone())?
    } else {
        constant_value(&Some(t.clone()), &s.initial, types, cs, disabled)?
    };
    if v.ty() != t {
        return Err(format!("state type mismatch: {}", s.name));
    }
    v.validate()?;
    Ok(v)
}

/// Compiles expression `e` (`&Expr`) as a pure generated function using `env` (`&mut Env`) and
/// lexical `args` (`&[(String, Type)]`). `expected` (`Option<Type>`) optionally constrains the
/// result.
///
/// Returns `Result<(Id, Type)>` containing the function identifier and result type; appends the
/// function to `output` (`&mut Vec<Function>`) on success. Rejects void or mismatched results,
/// invalid reactive expressions and resource limits. Environment metadata may change before an
/// error.
fn binding(
    env: &mut Env<'_>,
    output: &mut Vec<Function>,
    e: &Expr,
    expected: Option<Type>,
    args: &[(String, Type)],
) -> Result<(Id, Type)> {
    let name = format!("_nexa_binding_{}", output.len());
    let id = Id::symbol("function", &name);
    let owner = env.owner;
    let mut g = Generator {
        env,
        local_nsi_functions: BTreeMap::new(),
        local_nsi_events: BTreeMap::new(),
        instance_names: BTreeSet::new(),
        nested_instances: BTreeMap::new(),
        nested_method_paths: BTreeSet::new(),
        nested_assignment_root: None,
        constants: BTreeMap::new(),
        names: args
            .iter()
            .enumerate()
            .map(|(i, (n, t))| (n.clone(), (i as u64, t.clone())))
            .collect(),
        locals: args.iter().map(|(_, t)| t.clone()).collect(),
        code: vec![],
        loop_regions: vec![],
        result: None,
        pure: true,
        asynchronous: false,
        expanding: vec![],
        replay: None,
        control: vec![],
        jit_open: false,
        jit_whole: false,
    };
    let ty = g.expr(e)?.ok_or("void binding")?;
    if expected.as_ref().is_some_and(|t| t != &ty) {
        return Err("binding property type mismatch".into());
    }
    g.emit(Op::Return)?;
    output.push(Function {
        id,
        name,
        owner,
        exported: false,
        asynchronous: false,
        signature: Signature {
            args: g.locals.clone(),
            result: Some(ty.clone()),
        },
        locals: g.locals,
        code: g.code,
    });
    Ok((id, ty))
}
// Explicit event arguments are pure binding expressions, never executed during rendering.
/// Builds a listener for `event` (`Id`) and named `handler` (`&str`) using `env` (`&mut Env`).
/// `payload` (`&[Type]`) describes the event signature, `arguments` (`Option<&[Expr]>`)
/// supplies explicit expressions, and `context` (`&[(String, Type)]`) supplies their lexical
/// parameters.
///
/// Returns `Result<ui::Listener>`; rejects unknown or nonvoid handlers, incompatible signatures
/// and invalid arguments. Appends generated argument bindings to `output` (`&mut
/// Vec<Function>`), possibly before a later error.
fn event_listener(
    env: &mut Env<'_>,
    output: &mut Vec<Function>,
    event: Id,
    payload: &[Type],
    handler: &str,
    arguments: Option<&[Expr]>,
    context: &[(String, Type)],
) -> Result<ui::Listener> {
    let (id, sig) = env
        .functions
        .get(handler)
        .cloned()
        .ok_or("unknown event handler")?;
    if sig.result.is_some() {
        return Err("event handler must be void".into());
    }
    let arguments = if let Some(expressions) = arguments {
        if expressions.len() != sig.args.len() {
            return Err("event argument count mismatch".into());
        }
        let mut ids = Vec::new();
        for (expression, ty) in expressions.iter().zip(sig.args) {
            ids.push(binding(env, output, expression, Some(ty), context)?.0);
        }
        Some(ids)
    } else {
        if sig.args != payload {
            return Err("event handler signature mismatch".into());
        }
        None
    };
    Ok(ui::Listener {
        event,
        handler: id,
        arguments,
        guards: vec![],
    })
}

/// Generates a synchronous setter for writable `target` (`&Expr`) receiving a value of `ty`
/// (`Type`). Uses `env` (`&mut Env`) and appends the function to `output` (`&mut
/// Vec<Function>`).
///
/// Returns `Result<Id>` identifying the setter. Rejects unsupported assignment targets, invalid
/// assignments and function limits; may update environment metadata during generation.
fn setter(env: &mut Env<'_>, output: &mut Vec<Function>, target: &Expr, ty: Type) -> Result<Id> {
    let name = format!("_nexa_setter_{}", output.len());
    let id = Id::symbol("function", &name);
    let owner = env.owner;
    let mut g = Generator {
        env,
        local_nsi_functions: BTreeMap::new(),
        local_nsi_events: BTreeMap::new(),
        instance_names: BTreeSet::new(),
        nested_instances: BTreeMap::new(),
        nested_method_paths: BTreeSet::new(),
        nested_assignment_root: None,
        constants: BTreeMap::new(),
        names: BTreeMap::from([("_nexa_value".into(), (0, ty.clone()))]),
        locals: vec![ty.clone()],
        code: vec![],
        loop_regions: vec![],
        result: None,
        pure: false,
        asynchronous: false,
        expanding: vec![],
        replay: None,
        control: vec![],
        jit_open: false,
        jit_whole: false,
    };
    let value = Expr::Name("_nexa_value".into());
    let statement = match target {
        Expr::Name(n) => Stmt::Set(n.clone(), value),
        Expr::Field(..) | Expr::Index(..) => Stmt::Assign(target.clone(), value),
        _ => return Err("binding requires writable state path".into()),
    };
    g.block(&[statement.into()])?;
    g.emit(Op::Return)?;
    output.push(Function {
        id,
        name,
        owner,
        exported: false,
        asynchronous: false,
        signature: Signature {
            args: vec![ty],
            result: None,
        },
        locals: g.locals,
        code: g.code,
    });
    Ok(id)
}

/// Compiles declaration `d` (`&Decl`) with its resolved signature in `env` (`&mut Env`). `name`
/// (`String`) and `exported` (`bool`) determine emitted metadata.
///
/// Returns `Result<()>`; appends the completed function to `output` (`&mut Vec<Function>`).
/// Rejects missing declarations, duplicate parameters, invalid bodies, missing nonvoid returns
/// and resource limits. Environment metadata may be updated before an error.
fn compile_function(
    env: &mut Env<'_>,
    output: &mut Vec<Function>,
    loop_regions: &mut Vec<nexa::execution::LoopRegion>,
    d: &Decl,
    name: String,
    exported: bool,
) -> Result<()> {
    compile_body(env, output, loop_regions, d, name, exported).map_err(|error| d.at.locate(error))
}
/// The work of `compile_function`.
fn compile_body(
    env: &mut Env<'_>,
    output: &mut Vec<Function>,
    loop_regions: &mut Vec<nexa::execution::LoopRegion>,
    d: &Decl,
    name: String,
    exported: bool,
) -> Result<()> {
    let (id, sig) = env
        .functions
        .get(&d.name)
        .cloned()
        .ok_or("function declaration missing")?;
    let owner = env.owner;
    let nested_method_paths = if env.struct_events.is_empty() {
        BTreeSet::new()
    } else {
        nested_method_candidates(&d.body)
    };
    let mut g = Generator {
        env,
        local_nsi_functions: BTreeMap::new(),
        local_nsi_events: BTreeMap::new(),
        instance_names: instance_receivers(&d.body),
        nested_instances: BTreeMap::new(),
        nested_method_paths,
        nested_assignment_root: None,
        constants: BTreeMap::new(),
        names: BTreeMap::new(),
        locals: vec![],
        code: vec![],
        loop_regions: vec![],
        result: sig.result.clone(),
        pure: false,
        asynchronous: d.asynchronous,
        expanding: vec![],
        replay: None,
        control: vec![],
        jit_open: false,
        jit_whole: false,
    };
    // A function declared in a `#jit` block starts with the JIT mark, and its
    // region reaches to the end of the function.
    if g.in_jit_block(d.at) {
        g.emit(Op::JitMark)?;
        g.jit_open = true;
        g.jit_whole = true;
    }
    for ((n, _), t) in d.params.iter().zip(&sig.args) {
        let source_type = match t {
            Type::Reference(ReferenceType::StructInstance(owner)) => owner.as_ref().clone(),
            _ => t.clone(),
        };
        if g.env.constants.contains_key(n)
            || g.env.computed.contains_key(n)
            || g.env.readonly.contains(n)
            || g.names
                .insert(n.clone(), (g.locals.len() as u64, source_type))
                .is_some()
        {
            return Err(format!("duplicate parameter {n}"));
        }
        g.locals.push(t.clone());
    }
    // Ordinary parameters are value copies. Allocate identities in fresh
    // internal slots only when their use requires them; do not change the
    // function ABI or borrow a caller's identity. A method's identity receiver
    // is already bound by the caller and must not be copied here.
    for (index, ((n, _), ty)) in d.params.iter().zip(&sig.args).enumerate() {
        if matches!(ty, Type::Reference(_)) {
            continue;
        }
        let argument = u64::try_from(index).map_err(|_| "parameter slot limit")?;
        let reference = Type::Reference(ReferenceType::StructInstance(Arc::new(ty.clone())));
        let needs_identity = g.instance_group(ty).is_some()
            && (g.instance_names.contains(n)
                || g.nested_method_paths
                    .iter()
                    .any(|(path, method)| path == n && g.identity_method(ty, method, &reference)));
        if needs_identity {
            let slot = g.temp(reference)?;
            g.names.insert(n.clone(), (slot, ty.clone()));
            g.emit(Op::LoadLocal(argument))?;
            g.store_local_value(slot)?;
        } else {
            g.prepare_nested_instances(argument, n, ty)?;
            g.refresh_nested_instances(argument, &[], true)?;
        }
    }
    let terminal = g.block(&d.body)?;
    if !terminal {
        if sig.result.is_some() {
            return Err(format!("missing return in {}", d.name));
        }
        g.emit(Op::Return)?;
    }
    loop_regions.extend(g.loop_regions.iter().map(|&(entry, end, kind)| {
        nexa::execution::LoopRegion {
            function: id,
            entry,
            end,
            kind,
        }
    }));
    output.push(Function {
        id,
        name,
        owner,
        exported,
        asynchronous: d.asynchronous,
        signature: sig,
        locals: g.locals,
        code: g.code,
    });
    Ok(())
}
#[derive(Clone)]
struct ComponentInfo {
    id: Id,
    events: Vec<ui::EventDef>,
    props: Vec<(String, Type, u64, Id)>,
    slots: Vec<(String, Id)>,
    states: Vec<(String, Type, u64)>,
}

/// Appends a state entry named `name` (`String`) with initial `value` (`Value`) to `m` (`&mut
/// Vec<State>`).
///
/// Returns `Result<u64>` containing its zero-based index. Rejects insertion if the state limit
/// is reached; uses the default state storage class.
fn insert_state(m: &mut Vec<State>, name: String, value: Value) -> Result<u64> {
    let i = m.len() as u64;
    m.push(State {
        name,
        initial: value,
        storage: Storage::State,
    });
    Ok(i)
}

/// System calls whose operands are compile-time symbols rather than stack values.
fn static_system_call(n: &str) -> bool {
    matches!(
        n,
        "nsi_fn_available"
            | "vm_feature_available"
            | "featureAvailable"
            | "feature"
            | "restrictOpcode"
            | "restrictFeature"
            | "subscribeNSI"
            | "subscribeHost"
    )
}

/// Checks whether identifier `n` (`&str`) conflicts with a built-in type, operation or reserved
/// compiler helper.
///
/// Returns `bool` without modifying compiler state.
fn reserved(n: &str) -> bool {
    static_system_call(n)
        || matches!(n, "unsubscribeNSI" | "unsubscribeHost")
        || numeric_type(n).is_some()
        || builtin(n).is_some()
        || [
            "LoadLib",
            "ResolveFromLib",
            "HasChunk",
            "ReadChunk",
            "some",
            "none",
            "if",
            "else",
            "elseif",
            "for",
            "slot",
            "scheduleTimer",
            "cancelTimer",
            "cancelTask",
        ]
        .contains(&n)
}

/// All files participate in one symbol table. Libraries are exact externally resolved binaries.
/// Compiles `sources` (`&[&str]`) as an application or library according to `library` (`bool`),
/// with dependency binaries `libraries` (`&[(String, Vec<u8>)]`). Library output requires
/// `compile_named` to supply the module identity.
///
/// Returns `Result<Module>` using the default contract registry. Propagates parsing, linking,
/// type, resource and verification errors.
pub fn compile(sources: &[&str], library: bool, libraries: &[(String, Vec<u8>)]) -> Result<Module> {
    compile_with_registry(sources, library, libraries, &contracts::Registry::default())
}

/// Compiles `sources` (`&[&str]`) with `library` (`bool`) selecting the output kind and
/// `libraries` (`&[(String, Vec<u8>)]`) providing dependency binaries. Uses the supplied
/// `registry` (`&contracts::Registry`) without a module identity. Library output requires
/// `compile_named` instead.
///
/// Returns `Result<Module>` or propagates compilation and verification errors.
pub fn compile_with_registry(
    sources: &[&str],
    library: bool,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
) -> Result<Module> {
    compile_named(sources, library, None, libraries, registry)
}

/// Compiles `sources` (`&[&str]`) into a verified `Result<Module>`. `library` (`bool`) selects
/// application or library output, `identity` (`Option<&str>`) provides the required canonical path for a library
/// (absent for an application), `libraries` (`&[(String, Vec<u8>)]`) supplies named dependency binaries, and
/// `registry` (`&contracts::Registry`) supplies host contracts and grants. Builds symbol
/// tables, resolves and specializes types and functions, generates bytecode and UI, and
/// verifies the module and dependency order. Rejects invalid source, dependency or contract
/// declarations, unresolved symbols, type errors and resource-limit violations. Does not modify
/// input sources or dependency binaries.
pub fn compile_named(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
) -> Result<Module> {
    compile_named_for_language(
        sources,
        library,
        identity,
        libraries,
        registry,
        Language::Sharp,
    )
}

/// Compiles a homogeneous source module using the selected existing NXBC language profile.
/// NX++ applications have a parameterless Main function without a result and no UI declarations.
pub fn compile_named_for_language(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    language: Language,
) -> Result<Module> {
    compile_versioned_for_language(
        sources, library, identity, libraries, registry, language, None,
    )
}

/// Compiles with an optional explicit numeric library release version.
/// Existing callers retain the default library version; executables have no library version.
pub fn compile_versioned_for_language(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    language: Language,
    version: Option<LibraryVersion>,
) -> Result<Module> {
    compile_with_feature_profile(
        sources,
        library,
        identity,
        libraries,
        registry,
        language,
        version,
        &[],
        &[],
        &[],
    )
}

/// Compiles file-backed NX sources with explicitly supplied compiler definitions.
/// `directories` must follow the order of `sources` and resolves #embed paths.
#[allow(clippy::too_many_arguments)]
pub fn compile_with_source_options(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    language: Language,
    version: Option<LibraryVersion>,
    definitions: &[String],
    directories: &[std::path::PathBuf],
) -> Result<Module> {
    compile_with_feature_profile(
        sources,
        library,
        identity,
        libraries,
        registry,
        language,
        version,
        definitions,
        directories,
        &[],
    )
}

/// Compile with explicit source-level feature restrictions from a trusted profile.
#[allow(clippy::too_many_arguments)]
pub fn compile_with_feature_profile(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    language: Language,
    version: Option<LibraryVersion>,
    definitions: &[String],
    directories: &[std::path::PathBuf],
    disabled: &[String],
) -> Result<Module> {
    compile_with_target_profile(
        sources,
        library,
        identity,
        libraries,
        registry,
        language,
        version,
        definitions,
        directories,
        disabled,
        false,
        &BTreeMap::new(),
    )
}

/// Compile NX source for WebAssembly, even when the compiler runs on a native host.
/// Active foreign-language directives are errors; inactive conditional blocks are skipped.
#[allow(clippy::too_many_arguments)]
pub fn compile_for_wasm(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    language: Language,
    version: Option<LibraryVersion>,
    definitions: &[String],
    directories: &[std::path::PathBuf],
    disabled: &[String],
) -> Result<Module> {
    compile_with_target_profile(
        sources,
        library,
        identity,
        libraries,
        registry,
        language,
        version,
        definitions,
        directories,
        disabled,
        true,
        &BTreeMap::new(),
    )
}

/** Compiles a project of `nexac build`. `aliases` maps the `alias` of a dependency in
 * `nexa.toml` to its module path; `@use ALIAS` then names that library. **/
#[allow(clippy::too_many_arguments)]
pub fn compile_project(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    language: Language,
    version: Option<LibraryVersion>,
    definitions: &[String],
    directories: &[std::path::PathBuf],
    disabled: &[String],
    wasm_target: bool,
    aliases: &BTreeMap<String, String>,
) -> Result<Module> {
    compile_with_target_profile(
        sources,
        library,
        identity,
        libraries,
        &contracts::Registry::default(),
        language,
        version,
        definitions,
        directories,
        disabled,
        wasm_target,
        aliases,
    )
}

#[allow(clippy::too_many_arguments)]
fn compile_with_target_profile(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    language: Language,
    version: Option<LibraryVersion>,
    definitions: &[String],
    directories: &[std::path::PathBuf],
    disabled: &[String],
    wasm_target: bool,
    aliases: &BTreeMap<String, String>,
) -> Result<Module> {
    let disabled = features::compiler_profile(disabled)?;
    let mut output = (Vec::new(), registry.clone());
    let collect = !wasm_target && !cfg!(target_arch = "wasm32");
    let mut module = compile_with_contract_config(
        sources,
        library,
        identity,
        libraries,
        registry,
        language,
        version,
        definitions,
        directories,
        &disabled,
        if collect { Some(&mut output) } else { None },
        wasm_target,
        nexa::foreign_build_features!(),
        aliases,
    )?;
    if collect && !output.0.is_empty() {
        attach_foreign_bindings(&mut module, output.0)?;
    }
    Ok(module)
}

/// Combine explicit compiler restrictions with physically excluded frontends.
/// A profile cannot reactivate a frontend removed at Rust build time.
pub fn compiler_profile(disabled: &[String]) -> Result<Vec<String>> {
    let mut disabled = disabled.to_vec();
    disabled.extend(
        features::BUILD_DISABLED_CAPABILITIES
            .iter()
            .map(|name| (*name).to_owned()),
    );
    features::compiler_profile(&disabled)
}

/// Compile an application and return its foreign bindings separately. The
/// caller must retain the returned registry and bindings for the runtime host.
/// No binary serialization, runtime activation or foreign process launch here.
pub fn compile_with_foreign_bindings(
    sources: &[&str],
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    language: Language,
    definitions: &[String],
    directories: &[std::path::PathBuf],
    disabled: &[String],
) -> Result<foreign::ForeignCompilation> {
    compile_foreign_bindings(
        sources,
        libraries,
        registry,
        language,
        definitions,
        directories,
        disabled,
        nexa::foreign_build_features!(),
    )
}

#[allow(clippy::too_many_arguments)]
fn compile_foreign_bindings(
    sources: &[&str],
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    language: Language,
    definitions: &[String],
    directories: &[std::path::PathBuf],
    disabled: &[String],
    build: nexa::foreign::BuildFeatures,
) -> Result<foreign::ForeignCompilation> {
    if cfg!(target_arch = "wasm32") {
        return Err("foreign-language compilation is not available on WASM".into());
    }
    let mut output = (Vec::new(), registry.clone());
    let module = compile_with_contract_config(
        sources,
        false,
        None,
        libraries,
        registry,
        language,
        None,
        definitions,
        directories,
        disabled,
        Some(&mut output),
        false,
        build,
        &BTreeMap::new(),
    )?;
    Ok(foreign::ForeignCompilation {
        module,
        bindings: output.0,
        registry: output.1,
    })
}

/// Compile a native application including its verified foreign-language section.
/// The separate binding API remains available for explicitly managed hosts.
pub fn compile_application_binary(
    sources: &[&str],
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    language: Language,
    definitions: &[String],
    directories: &[std::path::PathBuf],
    disabled: &[String],
) -> Result<Module> {
    compile_with_feature_profile(
        sources,
        false,
        None,
        libraries,
        registry,
        language,
        None,
        definitions,
        directories,
        disabled,
    )
}

fn attach_foreign_bindings(
    module: &mut Module,
    bindings: Vec<foreign::ForeignBinding>,
) -> Result<()> {
    module.execution.foreign_bindings = bindings;
    verifier::verify(module)
}

#[allow(clippy::too_many_arguments)]
fn compile_with_contract_config(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    language: Language,
    version: Option<LibraryVersion>,
    definitions: &[String],
    directories: &[std::path::PathBuf],
    disabled: &[String],
    foreign_output: Option<&mut (Vec<foreign::ForeignBinding>, contracts::Registry)>,
    wasm_target: bool,
    build: nexa::foreign::BuildFeatures,
    aliases: &BTreeMap<String, String>,
) -> Result<Module> {
    let profile = compiler_profile(disabled)?;
    let disabled = profile.as_slice();
    if language == Language::Sharp {
        features::require_compiler_feature(disabled, "nxsharp")?;
    }
    if library {
        features::require_compiler_feature(disabled, "dynlibs")?;
    }
    if library && identity.is_none() {
        return Err("library requires a module identity".into());
    }
    if !library && version.is_some() {
        return Err("library version requires library output".into());
    }
    let effective = embedded::effective_registry(registry)?;
    let registry = &effective;
    if sources.is_empty() {
        return Err("no source files".into());
    }
    if !directories.is_empty() && directories.len() != sources.len() {
        return Err("source directory count mismatch".into());
    }
    let mut ast = Ast::default();
    let mut source_features = 0;
    let mut filesystem_resources = BTreeMap::new();
    let mut embedded_resources = Vec::new();
    let definitions = directives::initial(definitions)?;
    let mut foreign_blocks = Vec::new();
    let mut jit_blocks: Vec<(u32, u32, u32)> = Vec::new();
    let jit_used = std::cell::RefCell::new(BTreeSet::new());
    for (i, src) in sources.iter().enumerate() {
        let source = if sources.len() > 1 { i as u32 + 1 } else { 0 };
        formatter::check(src).map_err(|error| in_source(source, error))?;
        let mut definitions = definitions.clone();
        let mut blocks = Vec::new();
        let prepared = directives::prepare(
            src,
            &mut definitions,
            directories.get(i).map(|p| p.as_path()),
            disabled,
            &mut source_features,
            &mut filesystem_resources,
            &mut embedded_resources,
            if foreign_output.is_some() {
                Some(&mut foreign_blocks)
            } else {
                None
            },
            wasm_target,
            build,
            &mut blocks,
        )
        .map_err(|error| in_source(source, error))?;
        jit_blocks.extend(blocks.into_iter().map(|(start, end)| (source, start, end)));
        let (tokens, lines) =
            lex_lines(&prepared, false).map_err(|error| in_source(source, error))?;
        let mut parser = Parser {
            t: tokens,
            p: 0,
            instance_handlers: vec![],
            instance_handler_prefix: 0,
            disabled_features: disabled.to_vec(),
            source,
            lines,
        };
        parser
            .parse(&mut ast)
            .map_err(|error| parser.last_read().locate(error))?;
    }
    // `@use u` names the library that a dependency with `alias = "u"` provides.
    if !aliases.is_empty() {
        for path in ast.imports.values_mut() {
            if let Some(target) = aliases.get(path.as_str()) {
                *path = target.clone();
            }
        }
        let mut paths = BTreeSet::new();
        if ast.imports.values().any(|path| !paths.insert(path)) {
            return Err("a library is used under two names".into());
        }
    }
    for component in &ast.components {
        source_features |= component.source_view_feature;
    }
    let mut foreign_paths = BTreeSet::new();
    for block in &foreign_blocks {
        let path = block.namespace(identity);
        if ast.imports.contains_key(&block.name)
            || ast.imports.values().any(|existing| existing == &path)
            || registry.has_alias(&path)
            || ast.host_functions.iter().any(|f| f.alias == path)
            || ast.host_events.iter().any(|e| e.alias == path)
            || registry.host_events().any(|event| event.alias == path)
            || !foreign_paths.insert(path.clone())
        {
            return Err(format!("conflicting foreign block {}", block.name));
        }
        ast.imports.insert(block.name.clone(), path);
    }

    let contracts = export_contracts(&ast, library)?;
    let config = &contracts;
    for name in config.types.keys() {
        if !ast.public_types.contains(name)
            || !(ast.types.contains_key(name) || ast.interfaces.contains_key(name))
        {
            return Err(format!(
                "type export implementation must be a public type: {name}"
            ));
        }
    }
    for name in config.interface_variants.keys() {
        if !config.types.contains_key(name) || !ast.interfaces.contains_key(name) {
            return Err(format!(
                "[variants] belongs above an exported interface: {name}"
            ));
        }
    }
    for name in config.components.keys() {
        if !ast.components.iter().any(|c| c.name == *name && c.exported) {
            return Err(format!(
                "component export implementation must be a public component: {name}"
            ));
        }
    }
    match language {
        Language::Sharp => {
            if !library
                && ast
                    .functions
                    .iter()
                    .any(|f| f.name == "Main" && f.method.is_none())
            {
                return Err("NX# entry must be component Main(), not fn Main()".into());
            }
        }
        Language::PlusPlus => {
            if !ast.components.is_empty() {
                return Err("NX++ profile forbids UI components".into());
            }
            if !library {
                let main = ast
                    .functions
                    .iter_mut()
                    .find(|f| f.name == "Main" && f.method.is_none())
                    .ok_or("NX++ application requires fn Main()")?;
                if !main.params.is_empty() || !main.generic.is_empty() {
                    return Err("NX++ Main must be parameterless and non-generic".into());
                }
                if main.result.is_some() {
                    return Err("NX++ Main must not return a value".into());
                }
                // The existing verifier and runtime require an exported entry point.
                main.exported = true;
            }
        }
    }
    // Validate dependency identities before resolving imports.
    let mut libs = BTreeMap::new();
    for (alias, b) in libraries {
        let m = binary::decode(b)?;
        if !valid_import_path(alias)
            || stdlib::reserved_path(alias)
            || embedded::contains(alias)
            || !m.library
            || m.identity.as_deref() != Some(alias.as_str())
            || libs.insert(alias.clone(), m).is_some()
        {
            return Err("invalid/duplicate library".into());
        }
    }
    embedded::complete(&mut libs, ast.imports.values())?;
    for path in ast.imports.values() {
        if foreign_paths.contains(path) {
            if libs.contains_key(path) {
                return Err("foreign block conflicts with a library".into());
            }
            continue;
        }
        if stdlib::reserved_path(path) {
            if !stdlib::has_package(path) {
                return Err(format!("unknown standard package {path}"));
            }
            continue;
        }
        let host_alias = registry.has_alias(path)
            || registry.host_events().any(|event| &event.alias == path)
            || ast.host_functions.iter().any(|f| &f.alias == path)
            || ast.host_events.iter().any(|e| &e.alias == path);
        if libs.contains_key(path) {
            features::require_compiler_feature(disabled, "dynlibs")?;
        }
        if libs.contains_key(path) && host_alias {
            return Err("ambiguous import alias".into());
        }
        if !libs.contains_key(path) && !host_alias {
            return Err(format!("missing declared library {path}"));
        }
    }
    if identity.is_some_and(|p| {
        !library || !valid_import_path(p) || stdlib::reserved_path(p) || embedded::contains(p)
    }) || (!ast.public_types.is_empty() && identity.is_none())
    {
        return Err("public library types require --module LIBRARY_PATH".into());
    }
    if let Some(path) = identity {
        // A public alias must not make two distinct local declarations share a nominal identity.
        let mut nominal_names = BTreeSet::new();
        for name in ast.types.keys().chain(ast.interfaces.keys()) {
            let nominal = config.types.get(name).map_or_else(
                || type_exports::nominal(path, name),
                |b| type_exports::versioned_nominal(path, &b.name, b.version),
            );
            if !nominal_names.insert(nominal) {
                return Err("duplicate nominal type identity".into());
            }
        }
        for (name, t) in &mut ast.types {
            if let Type::Struct(n, _) | Type::Enum(n, _, _) = t {
                *n = if let Some(binding) = config.types.get(name) {
                    type_exports::versioned_nominal(path, &binding.name, binding.version)
                } else {
                    type_exports::nominal(path, name)
                };
            }
        }
    }
    // Use a shared type table so qualified imports participate in nominal type resolution.
    let mut raw = ast.types.clone();
    let mut type_imports = vec![];
    for (alias, path) in &ast.imports {
        if path == nexa::process_contract::PATH
            && raw
                .insert(
                    format!("{alias}.Process"),
                    Type::Reference(ReferenceType::Process),
                )
                .is_some()
        {
            return Err("duplicate imported process type".into());
        }
        if path == "std/tcp"
            && raw
                .insert(
                    format!("{alias}.Connection"),
                    Type::Reference(ReferenceType::TcpConnection),
                )
                .is_some()
        {
            return Err("duplicate imported TCP type".into());
        }
        if path == "std/webrtc"
            && (raw
                .insert(
                    format!("{alias}.PeerConnection"),
                    Type::Reference(ReferenceType::WebRtcPeerConnection),
                )
                .is_some()
                || raw
                    .insert(
                        format!("{alias}.DataChannel"),
                        Type::Reference(ReferenceType::WebRtcDataChannel),
                    )
                    .is_some())
        {
            return Err("duplicate imported WebRTC type".into());
        }
        if path == "std/ssh"
            && (raw
                .insert(
                    format!("{alias}.Connection"),
                    Type::Reference(ReferenceType::SshConnection),
                )
                .is_some()
                || raw
                    .insert(
                        format!("{alias}.Channel"),
                        Type::Reference(ReferenceType::SshChannel),
                    )
                    .is_some())
        {
            return Err("duplicate imported SSH type".into());
        }
        if path == "std/websocket"
            && raw
                .insert(
                    format!("{alias}.Connection"),
                    Type::Reference(ReferenceType::WebSocketConnection),
                )
                .is_some()
        {
            return Err("duplicate imported WebSocket type".into());
        }
        if path == "std/tls"
            && raw
                .insert(
                    format!("{alias}.Connection"),
                    Type::Reference(ReferenceType::TlsConnection),
                )
                .is_some()
        {
            return Err("duplicate imported TLS type".into());
        }
        if path == "std/udp"
            && raw
                .insert(
                    format!("{alias}.Socket"),
                    Type::Reference(ReferenceType::UdpSocket),
                )
                .is_some()
        {
            return Err("duplicate imported UDP type".into());
        }
        if let Some(lib) = libs.get(path) {
            for c in lib.type_exports.iter().filter(|c| c.default) {
                let n = format!("{alias}.{}", c.name);
                if raw.insert(n.clone(), c.ty.clone()).is_some() {
                    return Err("duplicate imported type".into());
                }
                if c.interface {
                    ast.imported_interfaces.insert(
                        n,
                        c.methods
                            .iter()
                            .map(|(n, s)| (n.clone(), s.args.clone(), s.result.clone()))
                            .collect(),
                    );
                }
                type_imports.push(type_exports::TypeImport {
                    path: path.clone(),
                    contract: c.clone(),
                });
            }
        }
    }
    let mut types = BTreeMap::new();
    for (n, t) in &raw {
        let resolved = if type_exports::is_template(t) {
            type_exports::normalize(t, &raw, &mut |t, types| {
                resolve_type(t, types, &mut vec![n.clone()])
            })
        } else {
            resolve_type(&Type::Struct(n.clone(), vec![].into()), &raw, &mut vec![])
        }
        .map_err(|error| ast.located(n, error))?;
        types.insert(n.clone(), resolved);
    }
    let mut effective = effective;
    declare_host(&ast, &types, &libs, &mut effective)?;
    let mut foreign_bindings = Vec::new();
    for block in foreign_blocks {
        foreign_bindings.push(block.bind(identity, &types, &mut effective)?);
    }
    let registry = &effective;
    for f in &mut ast.functions {
        if let Some(method) = &f.method {
            if !f.generic.is_empty() {
                continue;
            }
            let t = resolve_type(&f.params[0].1, &types, &mut vec![])?;
            let Type::Struct(n, _) = t else {
                return Err("method requires struct".into());
            };
            f.name = method_name(&n, method);
        }
    }
    prepare_interfaces(&mut ast, &mut types, identity, config)?;
    // Resolve every event signature using the same nominal type table as fields
    // and functions. Events do not become fields or static module handlers.
    let mut struct_events = Vec::new();
    for (name, events) in &ast.struct_events {
        let owner = types.get(name).ok_or("missing struct event owner")?.clone();
        if let Some(params) = ast.generic_struct_event_params.get(name) {
            // Validate symbolic signatures even when no concrete instance is used.
            // Use the existing generic field validator; the synthetic descriptor
            // is never serialized or added to the real struct layout.
            for event in events {
                for arg in &event.args {
                    let template = type_exports::template(
                        name.clone(),
                        params.clone(),
                        vec![("argument".into(), arg.clone())],
                    );
                    type_exports::normalize(&template, &types, &mut |ty, table| {
                        resolve_type(ty, table, &mut vec![])
                    })?;
                }
            }
            continue;
        }
        let mut resolved = Vec::new();
        for event in events {
            let args = event
                .args
                .iter()
                .map(|ty| resolve_type(ty, &types, &mut vec![]))
                .collect::<Result<Vec<_>>>()?;
            resolved.push(nexa::execution::StructEvent {
                name: event.name.clone(),
                exported: event.exported,
                args,
            });
        }
        struct_events.push(nexa::execution::StructEvents {
            owner,
            events: resolved,
            specialization: None,
        });
    }
    // Import only the public portion of a concrete struct's event contracts.
    // The existing exact type import pins the defining library and type version.
    // Keep an empty public group for types whose exported methods emit private events.
    for imported in &type_imports {
        let owner = &imported.contract.ty;
        let lib = libs
            .get(&imported.path)
            .ok_or("missing struct event library")?;
        for group in lib.execution.struct_events.iter().filter(|group| {
            if let Some(s) = &group.specialization {
                matches!(owner, Type::Struct(name, _) if name == &s.template)
            } else {
                &group.owner == owner
            }
        }) {
            if struct_events
                .iter()
                .any(|existing| existing.owner == group.owner)
            {
                continue;
            }
            let events = group
                .events
                .iter()
                .filter(|event| event.exported)
                .map(|event| {
                    let args = binary::qualify_signature(
                        &Signature {
                            args: event.args.clone(),
                            result: None,
                        },
                        Some(imported.path.as_str()),
                    )?
                    .args;
                    Ok(nexa::execution::StructEvent {
                        name: event.name.clone(),
                        exported: true,
                        args,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            struct_events.push(nexa::execution::StructEvents {
                owner: group.owner.clone(),
                events,
                specialization: group.specialization.clone(),
            });
        }
    }
    let mut source_contracts = contracts::Registry::default();
    for contract in ast.nsi_functions.values_mut() {
        for ty in contract
            .signature
            .args
            .iter_mut()
            .chain(contract.signature.result.iter_mut())
        {
            *ty = resolve_type(ty, &types, &mut vec![])?;
        }
        source_contracts.register_nsi_function(contract.clone())?;
    }
    for contract in ast.nsi_events.values_mut() {
        for ty in &mut contract.args {
            *ty = resolve_type(ty, &types, &mut vec![])?;
        }
        source_contracts.register_nsi_event(contract.clone())?;
    }
    for function in ast.dynlib_functions.values_mut() {
        for ty in function
            .signature
            .args
            .iter_mut()
            .chain(function.signature.result.iter_mut())
        {
            *ty = resolve_type(ty, &types, &mut vec![])?;
        }
    }
    for alias in ast
        .nsi_functions
        .keys()
        .chain(ast.nsi_events.keys())
        .chain(ast.dynlib_functions.keys())
    {
        if types.contains_key(alias)
            || ast.imports.contains_key(alias)
            || ast.constants.iter().any(|(n, _, _)| n == alias)
            || ast.states.iter().any(|state| &state.name == alias)
            || ast.functions.iter().any(|f| &f.name == alias)
            || ast
                .components
                .iter()
                .any(|c| &c.name == alias || c.functions.iter().any(|f| &f.name == alias))
        {
            return Err(format!("conflicting source alias {alias}"));
        }
    }
    let mut type_exports = vec![];
    for name in &ast.public_types {
        let ty = types.get(name).ok_or("missing public type")?.clone();
        let interface = ast.interfaces.contains_key(name);
        let methods = if let Some(ms) = ast.interfaces.get(name) {
            ms.iter()
                .map(|(n, args, result)| {
                    Ok((
                        n.clone(),
                        Signature {
                            args: args
                                .iter()
                                .map(|t| resolve_type(t, &types, &mut vec![]))
                                .collect::<Result<_>>()?,
                            result: result
                                .as_ref()
                                .map(|t| resolve_type(t, &types, &mut vec![]))
                                .transpose()?,
                        },
                    ))
                })
                .collect::<Result<Vec<_>>>()?
        } else {
            vec![]
        };
        let binding = config.types.get(name);
        type_exports.push(type_exports::TypeExport {
            name: binding.map_or_else(|| name.clone(), |b| b.name.clone()),
            version: binding.map_or(SymbolVersion::INITIAL, |b| b.version),
            default: binding.is_none_or(|b| b.default),
            ty,
            interface,
            methods,
        });
    }
    // Evaluate declarations in source order so only preceding constants are visible.
    let mut constants = BTreeMap::new();
    for (n, t, e) in &ast.constants {
        if types.contains_key(n) || constants.contains_key(n) || reserved(n) {
            return Err(ast.located(n, "duplicate constant".into()));
        }
        let v = constant_value(t, e, &types, &constants, disabled)
            .map_err(|error| ast.located(n, error))?;
        constants.insert(n.clone(), v);
    }
    if !library {
        let exported = ast
            .functions
            .iter()
            .find(|f| f.exported && !f.generic.is_empty());
        if exported.is_some() || !ast.specializations.is_empty() {
            let at = exported.map_or_else(At::default, |f| f.at);
            return Err(at.locate("generic exports require a library".into()));
        }
    }
    specialize(
        &mut ast,
        &types,
        &libs,
        registry,
        &constants,
        &mut struct_events,
    )?;
    let mut states = vec![];
    let mut global_states = BTreeMap::new();
    let mut global_functions = BTreeMap::new();
    let mut global_async = BTreeSet::new();
    let mut names: BTreeSet<String> = types.keys().chain(constants.keys()).cloned().collect();
    for s in &ast.states {
        if library && s.storage != Storage::State {
            return Err(s
                .at
                .locate("store/persist are app-level declarations".into()));
        }
        if reserved(&s.name) || !names.insert(s.name.clone()) {
            return Err(s.at.locate(format!("duplicate declaration {}", s.name)));
        }
        let v = declared_state(s, &types, &constants, false, disabled)?;
        let t = v.ty();
        let i = insert_state(&mut states, s.name.clone(), v)?;
        states[limits::position(i)].storage = s.storage;
        global_states.insert(s.name.clone(), (i, t));
    }
    for (alias, function) in &ast.dynlib_functions {
        let ty = Type::Optional(Arc::new(Type::Reference(ReferenceType::Callable {
            asynchronous: false,
            signature: Arc::new(function.signature.clone()),
        })));
        let name = dynlib_state(alias);
        let i = insert_state(&mut states, name.clone(), Value::Optional(ty.clone(), None))?;
        global_states.insert(name, (i, ty));
    }
    for f in &ast.functions {
        if reserved(&f.name) || !names.insert(f.name.clone()) {
            return Err(f.at.locate(format!("duplicate declaration {}", f.name)));
        }
        let id = Id::symbol("function", &f.name);
        if f.asynchronous {
            global_async.insert(id);
        }
        let mut sig = signature(f, &types)?;
        if f.method.is_some() && instance_receivers(&f.body).contains("self") {
            let owner = sig.args.first().ok_or("missing method receiver")?.clone();
            if f.exported && (!library || !type_exports.iter().any(|export| !export.interface && (export.ty == owner
                || struct_events.iter().find(|group| group.owner == owner).and_then(|group| group.specialization.as_ref())
                    .is_some_and(|s| matches!(&export.ty, Type::Struct(name, _) if name == &s.template))))) {
                return Err(f.at.locate("exported event-emitting method requires a public struct in a library".into()));
            }
            if type_imports
                .iter()
                .any(|import| import.contract.ty == owner)
            {
                return Err(f
                    .at
                    .locate("event-emitting method requires a locally declared struct".into()));
            }
            if !struct_events.iter().any(|group| group.owner == owner) {
                return Err(f
                    .at
                    .locate("event-emitting method requires a local struct with events".into()));
            }
            sig.args[0] = Type::Reference(ReferenceType::StructInstance(Arc::new(owner)));
        }
        global_functions.insert(f.name.clone(), (id, sig));
    }
    let mut module_events = Vec::<nexa::execution::ModuleEvent>::new();
    let mut event_indices = BTreeMap::<String, usize>::new();
    // As with imported types, only verified, explicitly public library contracts
    // enter the source symbol table. Unused event imports are discarded below.
    for (alias, path) in &ast.imports {
        if let Some(lib) = libs.get(path) {
            for event in lib
                .execution
                .events
                .iter()
                .filter(|event| event.source.is_none() && event.exported)
            {
                let args = binary::qualify_signature(
                    &Signature {
                        args: event.args.clone(),
                        result: None,
                    },
                    Some(path.as_str()),
                )?
                .args;
                let index = module_events.len();
                event_indices.insert(format!("{alias}.{}", event.name), index);
                module_events.push(nexa::execution::ModuleEvent {
                    id: nexa::execution::ModuleEvent::identity(Some(path.as_str()), &event.name),
                    name: event.name.clone(),
                    source: Some(path.clone()),
                    exported: false,
                    args,
                    handlers: vec![],
                });
            }
        }
    }
    let mut explicit_events = BTreeSet::new();
    for declaration in &ast.module_events {
        let name = &declaration.name;
        if declaration.handler.is_none() && !explicit_events.insert(name.clone()) {
            return Err(format!("duplicate module event {name}"));
        }
        let args = declaration
            .args
            .iter()
            .map(|ty| resolve_type(ty, &types, &mut vec![]))
            .collect::<Result<Vec<_>>>()?;
        let index = if let Some(index) = event_indices.get(name).copied() {
            if module_events[index].args != args {
                return Err(format!("module event signature mismatch: {name}"));
            }
            index
        } else {
            if name.contains('.') {
                return Err(format!("unknown or private imported event {name}"));
            }
            if reserved(name)
                || !names.insert(name.clone())
                || ast.imports.contains_key(name)
                || ast.nsi_functions.contains_key(name)
                || ast.nsi_events.contains_key(name)
            {
                return Err(format!("conflicting module event {name}"));
            }
            let index = module_events.len();
            event_indices.insert(name.clone(), index);
            module_events.push(nexa::execution::ModuleEvent {
                id: nexa::execution::ModuleEvent::identity(None, name),
                name: name.clone(),
                source: None,
                exported: false,
                args,
                handlers: vec![],
            });
            index
        };
        if declaration.exported {
            module_events[index].exported = true;
        }
        if let Some(handler) = &declaration.handler {
            let (id, _) = global_functions
                .get(handler)
                .ok_or("missing module event handler")?;
            module_events[index].handlers.push(*id);
        }
    }
    let mut infos = BTreeMap::<String, ComponentInfo>::new();
    let mut root = None;
    for (ci, c) in ast.components.iter().enumerate() {
        if reserved(&c.name)
            || !names.insert(c.name.clone())
            || registry.components().any(|r| r.name == c.name)
        {
            return Err(format!("duplicate or reserved component {}", c.name));
        }
        if c.name == "Main" {
            if library || c.exported {
                return Err("Main is reserved for an app root".into());
            }
            if !c.props.is_empty() || !c.slots.is_empty() || !c.events.is_empty() {
                return Err("Main cannot declare props, slots or outgoing events".into());
            }
            root = Some(ci);
            continue;
        }
        let key = config.components.get(&c.name).map_or_else(
            || c.name.clone(),
            |b| ui::versioned_component_key(&b.name, b.version),
        );
        let id = Id::symbol("component", &key);
        let mut member = BTreeSet::new();
        let mut props = vec![];
        let mut slots = vec![];
        let mut owned = vec![];
        for (n, t) in &c.props {
            if reserved(n) || constants.contains_key(n) || !member.insert(n.clone()) {
                return Err("duplicate component prop".into());
            }
            let t = resolve_type(t, &types, &mut vec![])?;
            let i = insert_state(
                &mut states,
                format!("_nexa_c{ci}_p{}", props.len()),
                Value::try_zero(t.clone())?,
            )?;
            props.push((
                n.clone(),
                t,
                i,
                Id::symbol(&format!("component:{key}:prop"), n),
            ));
        }
        for s in &c.states {
            if reserved(&s.name)
                || constants.contains_key(&s.name)
                || !member.insert(s.name.clone())
            {
                return Err("duplicate component state".into());
            }
            let v = declared_state(s, &types, &constants, true, disabled)?;
            let t = v.ty();
            let i = insert_state(&mut states, format!("_nexa_c{ci}_s{}", owned.len()), v)?;
            owned.push((s.name.clone(), t, i));
        }
        for n in &c.slots {
            if !member.insert(n.clone()) {
                return Err("duplicate component slot".into());
            }
            slots.push((n.clone(), Id::symbol(&format!("component:{key}:slot"), n)));
        }
        let mut events = vec![];
        for (n, ts) in &c.events {
            if !member.insert(n.clone()) {
                return Err("duplicate component event".into());
            }
            let args = ts
                .iter()
                .map(|t| resolve_type(t, &types, &mut vec![]))
                .collect::<Result<Vec<_>>>()?;
            events.push(ui::EventDef {
                id: Id::symbol(&format!("component:{key}:event"), n),
                name: n.clone(),
                args,
            });
        }
        infos.insert(
            c.name.clone(),
            ComponentInfo {
                id,
                events,
                props,
                slots,
                states: owned,
            },
        );
    }
    if language == Language::Sharp && !library && root.is_none() {
        return Err(
            "NX# application requires component Main() with a view or virtual component Main()"
                .into(),
        );
    }
    let mut external_components = vec![];
    if !ast.components.is_empty() {
        for (alias, path) in &ast.imports {
            if let Some(lib) = libs.get(path) {
                if let Some(view) = &lib.ui {
                    for c in view
                        .components
                        .iter()
                        .filter(|c| c.exported && c.default && c.external.is_none())
                    {
                        let id = Id::symbol(&format!("component-import:{path}"), &c.name);
                        let mut props = vec![];
                        for (p, n) in c.props.iter().zip(&c.prop_names) {
                            let t = lib.states[limits::position(p.state)].initial.ty();
                            let state = insert_state(
                                &mut states,
                                format!(
                                    "_nexa_import_{}_p{}",
                                    external_components.len(),
                                    props.len()
                                ),
                                Value::try_zero(t.clone())?,
                            )?;
                            props.push((n.clone(), t, state, p.id));
                        }
                        let slots: Vec<_> = c
                            .slot_names
                            .iter()
                            .cloned()
                            .zip(c.slots.iter().copied())
                            .collect();
                        external_components.push(ui::ComponentDef {
                            virtual_component: c.virtual_component,
                            id,
                            name: format!("_nexa_import_{}", external_components.len()),
                            exported: false,
                            version: c.version,
                            default: false,
                            external: Some((path.clone(), c.id)),
                            prop_names: c.prop_names.clone(),
                            slot_names: c.slot_names.clone(),
                            events: c.events.clone(),
                            props: props
                                .iter()
                                .map(|(_, _, state, id)| ui::PropDef {
                                    id: *id,
                                    state: *state,
                                })
                                .collect(),
                            slots: c.slots.clone(),
                            initializers: vec![],
                            computed: vec![],
                            nodes: vec![],
                            hooks: [None; 5],
                            timers: vec![],
                        });
                        infos.insert(
                            format!("{alias}.{}", c.name),
                            ComponentInfo {
                                id,
                                events: c.events.clone(),
                                props,
                                slots,
                                states: vec![],
                            },
                        );
                    }
                }
            }
        }
    }
    let mut output = vec![];
    let mut loop_regions = vec![];
    let mut slice_helpers = vec![];
    let mut hosts = vec![];
    let mut imports = vec![];
    let empty = BTreeMap::new();
    let readonly = BTreeSet::new();
    {
        let mut env = Env {
            disabled_features: disabled,
            events: &[],
            module_events: &module_events,
            struct_events: &struct_events,
            constants: &constants,
            functions: &global_functions,
            async_ids: &global_async,
            states: &global_states,
            libraries: &libs,
            allowed: &ast.imports,
            imports: &mut imports,
            slice_helpers: &mut slice_helpers,
            registry,
            nsi_functions: &ast.nsi_functions,
            nsi_events: &ast.nsi_events,
            dynlib_functions: &ast.dynlib_functions,
            hosts: &mut hosts,
            computed: &empty,
            types: &types,
            readonly: &readonly,
            owner: None,
            jit_blocks: &jit_blocks,
            jit_used: &jit_used,
        };
        for f in &ast.functions {
            compile_function(
                &mut env,
                &mut output,
                &mut loop_regions,
                f,
                f.name.clone(),
                f.exported,
            )?;
        }
    }
    let mut view = None;
    if !ast.components.is_empty() {
        let mut v = ui::View {
            virtual_root: false,
            nodes: vec![],
            computed: vec![],
            components: external_components,
            hooks: [None; 5],
            timers: vec![],
            host: vec![],
        };
        for (ci, c) in ast.components.iter().enumerate() {
            let is_main = Some(ci) == root;
            let info = infos.get(&c.name);
            let owner = info.map(|x| x.id);
            let mut local_states = global_states.clone();
            let mut local_functions = global_functions.clone();
            let mut local_async = global_async.clone();
            let mut member = BTreeSet::new();
            let mut read = BTreeSet::new();
            if let Some(info) = info {
                for (n, t, i, _) in &info.props {
                    member.insert(n.clone());
                    read.insert(n.clone());
                    local_states.insert(n.clone(), (*i, t.clone()));
                }
                for (n, t, i) in &info.states {
                    member.insert(n.clone());
                    local_states.insert(n.clone(), (*i, t.clone()));
                }
                for (n, _) in &info.slots {
                    member.insert(n.clone());
                }
            } else {
                for s in &c.states {
                    if reserved(&s.name)
                        || constants.contains_key(&s.name)
                        || !member.insert(s.name.clone())
                        || local_states.contains_key(&s.name)
                        || global_functions.contains_key(&s.name)
                        || types.contains_key(&s.name)
                    {
                        return Err("duplicate Main state".into());
                    }
                    let val = declared_state(s, &types, &constants, false, disabled)?;
                    let t = val.ty();
                    let i = insert_state(&mut states, s.name.clone(), val)?;
                    local_states.insert(s.name.clone(), (i, t));
                }
            }
            for f in &c.functions {
                if reserved(&f.name)
                    || constants.contains_key(&f.name)
                    || !member.insert(f.name.clone())
                    || types.contains_key(&f.name)
                    || f.name == "Main"
                    || local_states.contains_key(&f.name)
                {
                    return Err("duplicate component function".into());
                }
                let id = Id::symbol(&format!("component:{}:function", c.name), &f.name);
                if f.asynchronous {
                    local_async.insert(id);
                }
                local_functions.insert(f.name.clone(), (id, signature(f, &types)?));
            }
            for n in c.computed.keys() {
                if reserved(n)
                    || constants.contains_key(n)
                    || !member.insert(n.clone())
                    || local_states.contains_key(n)
                    || local_functions.contains_key(n)
                    || types.contains_key(n)
                {
                    return Err("duplicate computed".into());
                }
            }
            let mut env = Env {
                disabled_features: disabled,
                events: info.map(|c| c.events.as_slice()).unwrap_or(&[]),
                module_events: &module_events,
                struct_events: &struct_events,
                constants: &constants,
                functions: &local_functions,
                async_ids: &local_async,
                states: &local_states,
                libraries: &libs,
                allowed: &ast.imports,
                imports: &mut imports,
                slice_helpers: &mut slice_helpers,
                registry,
                nsi_functions: &ast.nsi_functions,
                nsi_events: &ast.nsi_events,
                dynlib_functions: &ast.dynlib_functions,
                hosts: &mut hosts,
                computed: &c.computed,
                types: &types,
                readonly: &read,
                owner,
                jit_blocks: &jit_blocks,
                jit_used: &jit_used,
            };
            for (fi, f) in c.functions.iter().enumerate() {
                compile_function(
                    &mut env,
                    &mut output,
                    &mut loop_regions,
                    f,
                    format!("_nexa_c{ci}_f{fi}"),
                    false,
                )?;
            }
            let mut hooks = [None; 5];
            for (i, phase) in ["mount", "unmount", "suspend", "resume", "privacy"]
                .iter()
                .enumerate()
            {
                hooks[i] = local_functions
                    .get(&format!("_nexa_hook_{phase}"))
                    .map(|(id, _)| *id);
            }
            let timers = c
                .timers
                .iter()
                .map(|(name, ms, repeat)| {
                    Ok(ui::TimerDef {
                        handler: local_functions.get(name).ok_or("missing timer handler")?.0,
                        interval_ms: *ms,
                        repeat: *repeat,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            let mut nodes = vec![];
            let mut computed = vec![];
            let mut init = vec![];
            if let Some(info) = info {
                for (s, (_, t, i)) in c.states.iter().zip(&info.states) {
                    let (id, _) = binding(&mut env, &mut output, &s.initial, Some(t.clone()), &[])?;
                    init.push(ui::Initializer {
                        state: *i,
                        function: id,
                    });
                }
            }
            for e in c.computed.values() {
                computed.push(binding(&mut env, &mut output, e, None, &[])?.0);
            }
            let mut cx = NodeCompiler {
                env: &mut env,
                output: &mut output,
                infos: &infos,
                own: info,
                nodes: &mut nodes,
            };
            if let Some(view) = &c.view {
                cx.node(view, None, None, &[], false)?;
            }
            if is_main {
                v.virtual_root = c.virtual_component;
                v.nodes = nodes;
                v.computed = computed;
                v.hooks = hooks;
                v.timers = timers;
            } else {
                let info = info.ok_or("missing component info")?;
                let binding = config.components.get(&c.name);
                v.components.push(ui::ComponentDef {
                    virtual_component: c.virtual_component,
                    id: info.id,
                    name: binding.map_or_else(|| c.name.clone(), |b| b.name.clone()),
                    exported: c.exported,
                    version: binding.map_or(SymbolVersion::INITIAL, |b| b.version),
                    default: c.exported && binding.is_none_or(|b| b.default),
                    external: None,
                    prop_names: info.props.iter().map(|(n, _, _, _)| n.clone()).collect(),
                    slot_names: info.slots.iter().map(|(n, _)| n.clone()).collect(),
                    events: info.events.clone(),
                    props: info
                        .props
                        .iter()
                        .map(|(_, _, state, id)| ui::PropDef {
                            id: *id,
                            state: *state,
                        })
                        .collect(),
                    slots: info.slots.iter().map(|(_, id)| *id).collect(),
                    initializers: init,
                    computed,
                    nodes,
                    hooks,
                    timers,
                });
            }
        }
        v.host = host_components_in_use(&v, registry);
        view = Some(v);
    }
    // Collect declared binary dependencies independently of host and standard-library imports.
    let dependencies: Vec<String> = ast
        .imports
        .values()
        .filter(|p| libs.contains_key(*p))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let dependency_versions = dependencies
        .iter()
        .map(|path| {
            let version = libs
                .get(path)
                .and_then(|lib| lib.library_version)
                .ok_or("missing library version")?;
            Ok((path.clone(), version))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    output.extend(slice_helpers);
    loop_regions.sort_by_key(|r| (r.function, r.entry));
    let emitted_events: BTreeSet<_> = output
        .iter()
        .flat_map(|f| f.code.iter())
        .filter_map(|op| {
            if let Op::Emit(id) = op {
                Some(*id)
            } else {
                None
            }
        })
        .collect();
    module_events.retain(|event| {
        event.source.is_none() || !event.handlers.is_empty() || emitted_events.contains(&event.id)
    });
    let function_exports = if library {
        output
            .iter()
            .filter(|f| f.exported && f.owner.is_none())
            .map(FunctionExport::initial)
            .collect()
    } else {
        vec![]
    };
    let mut m = Module {
        jit: false,
        language,
        library,
        identity: identity.map(str::to_owned),
        library_version: library.then_some(version.unwrap_or(LibraryVersion::INITIAL)),
        dependency_versions,
        function_exports,
        type_exports,
        type_imports,
        dependencies,
        execution: nexa::execution::ExecutionDescriptors {
            events: module_events,
            struct_events,
            disabled_features: disabled.to_vec(),
            loop_regions,
            source_features: Some(source_features),
            filesystem_resources,
            embedded_resources,
            ..Default::default()
        },
        hosts,
        imports,
        states,
        functions: output,
        ui: view,
    };
    // JIT is used as soon as a function is marked; the flag lets the VM translate them.
    m.jit = m
        .functions
        .iter()
        .any(|f| f.code.iter().any(|op| matches!(op, Op::JitMark)));
    check_jit(&m, &ast, &jit_blocks, &jit_used.borrow())?;
    crate::export_config::apply(&mut m, &config.functions)?;
    // Validate generated bytecode, dependency order and host UI contracts before returning the module.
    verifier::verify(&m)?;
    if wasm_target || cfg!(target_arch = "wasm32") {
        nexa::foreign::verify_wasm_graph(&m, &libs)?;
    } else {
        build.verify_graph(&m, &libs)?;
    }
    ui::verify_registry(&m, registry)?;
    if let Some(output) = foreign_output {
        foreign::finalize(&mut foreign_bindings, &m)?;
        *output = (foreign_bindings, effective);
    }
    Ok(m)
}
/// Report a `#jit` block that marked no code, and marked code the JIT cannot
/// translate, at the line of its function.
fn check_jit(
    m: &Module,
    ast: &Ast,
    blocks: &[(u32, u32, u32)],
    used: &BTreeSet<usize>,
) -> Result<()> {
    for (index, &(source, start, _)) in blocks.iter().enumerate() {
        if !used.contains(&index) {
            return Err(At {
                source,
                line: start,
            }
            .locate("the #jit block contains no function or statement to translate".into()));
        }
    }
    for (index, f) in m.functions.iter().enumerate() {
        if !nexa::jit_analysis::marked(m, index) {
            continue;
        }
        if let Err(error) = nexa::jit_analysis::check(m, index) {
            let declarations: Vec<At> = ast
                .functions
                .iter()
                .chain(ast.components.iter().flat_map(|c| c.functions.iter()))
                .map(|d| d.at)
                .collect();
            let declared = ast
                .functions
                .iter()
                .chain(ast.components.iter().flat_map(|c| c.functions.iter()))
                .find(|d| d.name == f.name)
                .map_or(At { source: 0, line: 0 }, |d| d.at);
            // A block in the body is reported at its own line: the first block
            // after the declaration and before the next one.
            let next = declarations
                .iter()
                .filter(|d| d.source == declared.source && d.line > declared.line)
                .map(|d| d.line)
                .min()
                .unwrap_or(u32::MAX);
            let at = blocks
                .iter()
                .find(|&&(source, start, end)| {
                    source == declared.source
                        && start > declared.line
                        && end < next
                        && declared.line != 0
                })
                .map_or(declared, |&(source, line, _)| At { source, line });
            return Err(at.locate(format!(
                "#jit code in {} cannot be translated: {error}",
                f.name
            )));
        }
    }
    Ok(())
}
#[derive(Clone, Copy)]
enum Dest {
    Host(Id),
    Custom(Id),
}
/// UI template lowering context with access to emitted functions and component metadata.
struct NodeCompiler<'a, 'b, 'c> {
    env: &'a mut Env<'b>,
    output: &'a mut Vec<Function>,
    infos: &'c BTreeMap<String, ComponentInfo>,
    own: Option<&'c ComponentInfo>,
    nodes: &'a mut Vec<ui::Node>,
}
// Lower event directives before type checking. They are members of the nearest
// real component, not host nodes. Only if/else may be transparent for events.
/// Normalizes UI tree `n` (`&mut UiNode`) by moving event directives and conditional labels
/// into their enclosing component.
///
/// Returns `Result<()>`. Rejects standalone event directives and ambiguous or mixed text
/// content; recursively updates child nodes. The tree may be partially modified when an error
/// is returned.
fn normalize_ui(n: &mut UiNode) -> Result<()> {
    let mut pending = vec![n];
    while let Some(node) = pending.pop() {
        normalize_ui_one(node)?;
        pending.extend(node.children.iter_mut().rev());
    }
    Ok(())
}

/// Normalizes one node; its descendants are visited by the outer worklist.
fn normalize_ui_one(n: &mut UiNode) -> Result<()> {
    let at = n.at;
    normalize_members(n).map_err(|error| at.locate(error))
}
/// The work of `normalize_ui_one`.
fn normalize_members(n: &mut UiNode) -> Result<()> {
    if n.component == "_nexa_event" || n.component == "on" {
        return Err("event directive requires an enclosing component".into());
    }
    if ["if", "else", "for", "slot"].contains(&n.component.as_str()) {
        return Ok(());
    }
    let mut children = vec![];
    let mut labels = vec![];
    for child in std::mem::take(&mut n.children) {
        let (visual, label) = extract_members(child, &mut n.events, &mut n.conditions, &[])?;
        if let Some(c) = visual {
            children.push(c);
        }
        if let Some(e) = label {
            labels.push(e);
        }
    }
    if labels.len() > 1 || (!labels.is_empty() && n.properties.iter().any(|(k, _)| k == "text")) {
        return Err("conditional text must be the sole text content; use a separate text component otherwise".into());
    }
    if let Some(e) = labels.pop() {
        n.properties.push(("text".into(), e));
    }
    if !children.is_empty()
        && n.properties.iter().any(|(k, _)| k == "text")
        && n.properties
            .iter()
            .any(|(k, e)| k == "text" && matches!(e, Expr::Text(_) | Expr::Choice(..)))
    {
        return Err("mixed text and child components require separate text components".into());
    }
    n.children = children;
    Ok(())
}

/// Extracts member directives from owned `child` (`UiNode`). Appends event records to `events`
/// (`&mut Vec<(String, String, Option<Vec<Expr>>, Vec<(usize, bool)>)>`) and condition
/// expressions to `conditions` (`&mut Vec<Expr>`); `guards` (`&[(usize, bool)]`) identifies
/// enclosing conditional branches.
///
/// Returns `Result<(Option<UiNode>, Option<Expr>)>` with remaining visual node and extracted
/// label. Rejects malformed directives, conflicting text, invalid else placement and
/// event/condition limits. Accumulators may be partially modified on error.
#[allow(clippy::type_complexity)]
fn extract_members(
    child: UiNode,
    events: &mut Vec<(String, String, Option<Vec<Expr>>, Vec<(usize, bool)>)>,
    conditions: &mut Vec<Expr>,
    guards: &[(usize, bool)],
) -> Result<(Option<UiNode>, Option<Expr>)> {
    enum Return {
        Member(Option<UiNode>, Option<Expr>),
        Else(Option<UiNode>, Option<Expr>),
    }
    enum Await {
        None,
        Child,
        Else,
    }
    struct Conditional {
        child: UiNode,
        condition: Expr,
        before: usize,
        yes: Vec<(usize, bool)>,
        no: Vec<(usize, bool)>,
        children: std::vec::IntoIter<UiNode>,
        visual: Vec<UiNode>,
        labels: Vec<Expr>,
        else_node: Option<UiNode>,
        else_label: Option<Expr>,
        waiting: Await,
    }
    struct Otherwise {
        node: UiNode,
        children: std::vec::IntoIter<UiNode>,
        visual: Vec<UiNode>,
        label: Option<Expr>,
        guards: Vec<(usize, bool)>,
        waiting: bool,
    }
    #[allow(clippy::large_enum_variant)]
    enum Step {
        Enter(UiNode, Vec<(usize, bool)>),
        If(Conditional),
        Else(Otherwise),
    }
    let mut pending = vec![Step::Enter(child, guards.to_vec())];
    let mut returned = None;
    while let Some(step) = pending.pop() {
        match step {
            Step::Enter(mut child, guards) => {
                if child.component == "_nexa_event" {
                    if child.events.len() != 1
                        || !child.properties.is_empty()
                        || !child.children.is_empty()
                        || child.sensitive
                        || child.slot.is_some()
                    {
                        return Err("invalid event directive".into());
                    }
                    let (event, handler, args, _) =
                        child.events.pop().ok_or("event directive missing")?;
                    events.push((event, handler, args, guards));
                    returned = Some(Return::Member(None, None));
                    continue;
                }
                if child.component != "if" || !contains_member(&child) {
                    returned = Some(Return::Member(Some(child), None));
                    continue;
                }
                if child.properties.iter().filter(|(k, _)| k == "when").count() != 1 {
                    return Err("if requires when".into());
                }
                let condition = attr(&child, "when")?.clone();
                let index = conditions.len();
                conditions.push(condition.clone());
                let mut yes = guards.clone();
                yes.push((index, true));
                let mut no = guards;
                no.push((index, false));
                let children = std::mem::take(&mut child.children).into_iter();
                pending.push(Step::If(Conditional {
                    child,
                    condition,
                    before: events.len(),
                    yes,
                    no,
                    children,
                    visual: vec![],
                    labels: vec![],
                    else_node: None,
                    else_label: None,
                    waiting: Await::None,
                }));
            }
            Step::If(mut state) => {
                match state.waiting {
                    Await::Child => {
                        let Some(Return::Member(node, label)) = returned.take() else {
                            return Err("UI member processing state".into());
                        };
                        if let Some(node) = node {
                            state.visual.push(node);
                        }
                        if let Some(label) = label {
                            state.labels.push(label);
                        }
                    }
                    Await::Else => {
                        let Some(Return::Else(node, label)) = returned.take() else {
                            return Err("UI else processing state".into());
                        };
                        state.else_node = node;
                        state.else_label = label;
                    }
                    Await::None => {}
                }
                state.waiting = Await::None;
                if let Some(mut child) = state.children.next() {
                    if child.component == "else" {
                        if state.children.len() != 0
                            || state.else_node.is_some()
                            || child.properties.iter().any(|(k, _)| k != "text")
                            || child.slot.is_some()
                            || child.sensitive
                            || !child.events.is_empty()
                            || !child.twoway.is_empty()
                        {
                            return Err("else must be the final child of if".into());
                        }
                        let label = take_label(&mut child)?;
                        let children = std::mem::take(&mut child.children).into_iter();
                        let guards = state.no.clone();
                        state.waiting = Await::Else;
                        pending.push(Step::If(state));
                        pending.push(Step::Else(Otherwise {
                            node: child,
                            children,
                            visual: vec![],
                            label,
                            guards,
                            waiting: false,
                        }));
                    } else {
                        let guards = state.yes.clone();
                        state.waiting = Await::Child;
                        pending.push(Step::If(state));
                        pending.push(Step::Enter(child, guards));
                    }
                    continue;
                }
                let mut label = take_label(&mut state.child)?;
                for e in state.labels {
                    if label.replace(e).is_some() {
                        return Err("multiple conditional text fragments".into());
                    }
                }
                let has_text = label.is_some() || state.else_label.is_some();
                let has_members = events.len() != state.before || has_text;
                if has_members
                    && (state.child.sensitive
                        || state.child.slot.is_some()
                        || !state.child.events.is_empty()
                        || !state.child.twoway.is_empty()
                        || state.child.properties.len() != 1)
                {
                    return Err("event/text conditional requires only when".into());
                }
                if has_text && (!state.visual.is_empty() || state.else_node.is_some()) {
                    return Err("mixed conditional text and child components".into());
                }
                if let Some(node) = state.else_node {
                    state.visual.push(node);
                }
                state.child.children = state.visual;
                let label = if has_text {
                    let empty = || Expr::Val(Value::text("").expect("empty text"));
                    Some(Expr::Choice(
                        Box::new(state.condition),
                        Box::new(label.unwrap_or_else(empty)),
                        Box::new(state.else_label.unwrap_or_else(empty)),
                    ))
                } else {
                    None
                };
                let visual = if has_members && state.child.children.is_empty() {
                    None
                } else {
                    Some(state.child)
                };
                returned = Some(Return::Member(visual, label));
            }
            Step::Else(mut state) => {
                if state.waiting {
                    let Some(Return::Member(node, label)) = returned.take() else {
                        return Err("UI else member processing state".into());
                    };
                    if let Some(node) = node {
                        state.visual.push(node);
                    }
                    if let Some(label) = label {
                        if state.label.replace(label).is_some() {
                            return Err("multiple conditional text fragments".into());
                        }
                    }
                }
                if let Some(child) = state.children.next() {
                    let guards = state.guards.clone();
                    state.waiting = true;
                    pending.push(Step::Else(state));
                    pending.push(Step::Enter(child, guards));
                } else {
                    state.node.children = state.visual;
                    let node = if state.node.children.is_empty() {
                        None
                    } else {
                        Some(state.node)
                    };
                    returned = Some(Return::Else(node, state.label));
                }
            }
        }
    }
    let Some(Return::Member(node, label)) = returned else {
        return Err("UI member processing state".into());
    };
    Ok((node, label))
}

/// Checks whether UI node `n` (`&UiNode`) is an internal event directive or contains event/text
/// members through transparent if/else nodes.
///
/// Returns `bool`; does not modify the tree.
fn contains_member(n: &UiNode) -> bool {
    let mut pending = vec![n];
    while let Some(node) = pending.pop() {
        if node.component == "_nexa_event" {
            return true;
        }
        if ["if", "else"].contains(&node.component.as_str()) {
            if node
                .properties
                .iter()
                .any(|(k, e)| k == "text" && matches!(e, Expr::Text(_)))
            {
                return true;
            }
            pending.extend(node.children.iter().rev());
        }
    }
    false
}

/// Removes body-text property from `n` (`&mut UiNode`) and returns it as
/// `Result<Option<Expr>>`. Rejects non-body text expressions or duplicate labels. Rebuilds the
/// remaining property list on success; an error may leave the original list emptied.
fn take_label(n: &mut UiNode) -> Result<Option<Expr>> {
    let mut result = None;
    let mut keep = vec![];
    for (k, e) in std::mem::take(&mut n.properties) {
        if k == "text" {
            if !matches!(&e, Expr::Text(_)) {
                return Err("conditional text must be body text".into());
            }
            if result.replace(e).is_some() {
                return Err("duplicate conditional text".into());
            }
        } else {
            keep.push((k, e));
        }
    }
    n.properties = keep;
    Ok(result)
}

/// Looks up property `name` (`&str`) on UI node `n` (`&UiNode`).
///
/// Returns `Result<&Expr>` borrowing the expression from the node, or an error if the property
/// is missing.
fn attr<'a>(n: &'a UiNode, name: &str) -> Result<&'a Expr> {
    n.properties
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, e)| e)
        .ok_or_else(|| format!("missing {}.{}", n.component, name))
}

/// Extracts an identifier string from expression `e` (`&Expr`).
///
/// Returns `Result<String>` only for a literal string accepted by `valid_name`; rejects other
/// expressions or invalid identifiers.
fn literal_string(e: &Expr) -> Result<String> {
    if let Expr::Val(Value::String(s)) = e {
        if valid_name(s) {
            return Ok(s.to_string());
        }
    }
    Err("expected literal identifier string".into())
}
impl NodeCompiler<'_, '_, '_> {
    /// Resolves slot `name` (`&str`) on destination `d` (`Dest`), consulting the host registry
    /// or compiled custom component metadata.
    ///
    /// Returns `Result<Id>` or an unknown-slot error. Does not change the compiler.
    fn slot(&self, d: Dest, name: &str) -> Result<Id> {
        match d {
            Dest::Host(id) => self
                .env
                .registry
                .component(id)
                .and_then(|c| c.slots.iter().find(|s| s.name == name))
                .map(|s| s.id),
            Dest::Custom(id) => self
                .infos
                .values()
                .find(|c| c.id == id)
                .and_then(|c| c.slots.iter().find(|(n, _)| n == name))
                .map(|(_, id)| *id),
        }
        .ok_or_else(|| format!("unknown slot {name}"))
    }

    /// Compiles UI node `n` (`&UiNode`) into the template. `parent` (`Option<u64>`) is the
    /// parent index; `dest` (`Option<(Dest, Id)>`) is the inherited destination and default
    /// slot; `args` (`&[(String, Type)]`) supplies lexical binding arguments; `else_allowed`
    /// (`bool`) permits a final else branch.
    ///
    /// Returns `Result<()>`, adding nodes, bindings and listeners recursively. Rejects invalid
    /// components, slots, control flow, event signatures, properties and node limits. Output
    /// and environment metadata may be partially updated on failure.
    fn node(
        &mut self,
        n: &UiNode,
        parent: Option<u64>,
        dest: Option<(Dest, Id)>,
        args: &[(String, Type)],
        else_allowed: bool,
    ) -> Result<()> {
        let mut pending = vec![(n, parent, dest, args.to_vec(), else_allowed)];
        while let Some((node, parent, dest, args, else_allowed)) = pending.pop() {
            let (index, next_dest, child_args, is_if) = self
                .node_single(node, parent, dest, &args, else_allowed)
                .map_err(|error| node.at.locate(error))?;
            for (i, child) in node.children.iter().enumerate().rev() {
                pending.push((
                    child,
                    Some(index),
                    next_dest,
                    child_args.clone(),
                    is_if && i + 1 == node.children.len(),
                ));
            }
        }
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    fn node_single(
        &mut self,
        n: &UiNode,
        parent: Option<u64>,
        dest: Option<(Dest, Id)>,
        args: &[(String, Type)],
        else_allowed: bool,
    ) -> Result<(u64, Option<(Dest, Id)>, Vec<(String, Type)>, bool)> {
        let index = self.nodes.len() as u64;
        let mut names = BTreeSet::new();
        if n.properties.iter().any(|(n, _)| !names.insert(n)) {
            return Err("duplicate UI property".into());
        }
        let slot = if let Some((d, default)) = dest {
            Some(if let Some(s) = &n.slot {
                self.slot(d, s)?
            } else {
                default
            })
        } else {
            if n.slot.is_some() {
                return Err("root cannot specify a slot".into());
            }
            None
        };
        if !n.twoway.is_empty()
            && (self.infos.contains_key(&n.component)
                || ["if", "else", "for", "slot"].contains(&n.component.as_str()))
        {
            return Err("two-way binding requires a host component".into());
        }
        let kind;
        let component;
        let mut bindings = vec![];
        let mut listeners = vec![];
        let mut next_dest = dest;
        let mut child_args = args.to_vec();
        let mut guards = BTreeMap::new();
        for (_, _, _, path) in &n.events {
            for &(i, _) in path {
                if let std::collections::btree_map::Entry::Vacant(e) = guards.entry(i) {
                    let expr = n.conditions.get(i).ok_or("unknown event condition")?;
                    e.insert(binding(self.env, self.output, expr, Some(Type::Bool), args)?.0);
                }
            }
        }
        match n.component.as_str() {
            "if" => {
                if parent.is_none() || n.properties.len() != 1 || !n.events.is_empty() {
                    return Err("if requires when and a parent".into());
                }
                let (id, _) = binding(
                    self.env,
                    self.output,
                    attr(n, "when")?,
                    Some(Type::Bool),
                    args,
                )?;
                kind = ui::NodeKind::If(id);
                component = Id::symbol("control", "if");
            }
            "else" => {
                if !else_allowed
                    || !n.properties.is_empty()
                    || !n.events.is_empty()
                    || n.slot.is_some()
                {
                    return Err("else must be the final child of if".into());
                }
                kind = ui::NodeKind::Else;
                component = Id::symbol("control", "else");
            }
            "for" => {
                features::require_compiler_feature(self.env.disabled_features, "loop.range")?;
                if parent.is_none() || n.properties.len() != 3 || !n.events.is_empty() {
                    return Err("for requires each, as and key".into());
                }
                let (source, t) = binding(self.env, self.output, attr(n, "each")?, None, args)?;
                let item = t.element()?;
                let name = literal_string(attr(n, "as")?)?;
                if reserved(&name)
                    || args.iter().any(|(n, _)| n == &name)
                    || self.env.states.contains_key(&name)
                    || self.env.computed.contains_key(&name)
                {
                    return Err("range name shadows a declaration".into());
                }
                child_args.push((name, item));
                let (key, t) = binding(self.env, self.output, attr(n, "key")?, None, &child_args)?;
                if !t.key() {
                    return Err("range key must be int, byte, bool or string".into());
                }
                kind = ui::NodeKind::For { source, key };
                component = Id::symbol("control", "for");
            }
            "slot" => {
                if parent.is_none()
                    || n.properties.len() != 1
                    || !n.events.is_empty()
                    || !n.children.is_empty()
                {
                    return Err("slot outlet requires name and a parent".into());
                }
                let name = literal_string(attr(n, "name")?)?;
                let id = self
                    .own
                    .and_then(|c| c.slots.iter().find(|(n, _)| n == &name))
                    .map(|(_, id)| *id)
                    .ok_or("undeclared slot outlet")?;
                kind = ui::NodeKind::Outlet(id);
                component = Id::symbol("control", "slot");
            }
            name => {
                if let Some(c) = self.infos.get(name) {
                    component = c.id;
                    kind = ui::NodeKind::Custom;
                    for (name, handler, arguments, path) in &n.events {
                        let event = c
                            .events
                            .iter()
                            .find(|e| &e.name == name)
                            .ok_or("unknown custom component event")?;
                        let mut listener = event_listener(
                            self.env,
                            self.output,
                            event.id,
                            &event.args,
                            handler,
                            arguments.as_deref(),
                            args,
                        )?;
                        listener.guards = path.iter().map(|(i, yes)| (guards[i], *yes)).collect();
                        listeners.push(listener);
                    }
                    if n.properties.len() != c.props.len() {
                        return Err(format!("all props required for {name}"));
                    }
                    for (name, t, _, id) in &c.props {
                        bindings.push(ui::Binding {
                            property: *id,
                            function: binding(
                                self.env,
                                self.output,
                                attr(n, name)?,
                                Some(t.clone()),
                                args,
                            )?
                            .0,
                        });
                    }
                    if !n.children.is_empty() {
                        let default = c
                            .slots
                            .iter()
                            .find(|(n, _)| n == "content")
                            .or_else(|| c.slots.first())
                            .ok_or("component has no slots")?
                            .1;
                        next_dest = Some((Dest::Custom(component), default));
                    }
                } else {
                    kind = ui::NodeKind::Host;
                    let c = match ui::named_component(self.env.registry, name) {
                        Ok(c) => c,
                        Err(error) => {
                            let mut chars = name.chars();
                            let first = chars.next().ok_or_else(|| error.clone())?;
                            if !first.is_ascii_uppercase() {
                                return Err(error);
                            }
                            let alternate =
                                format!("{}{}", first.to_ascii_lowercase(), chars.as_str());
                            ui::named_component(self.env.registry, &alternate).map_err(|_| error)?
                        }
                    }
                    .clone();
                    component = c.id;
                    for (name, e) in &n.properties {
                        let p = c
                            .properties
                            .iter()
                            .find(|p| p.name == *name)
                            .ok_or_else(|| format!("unknown property {}.{}", n.component, name))?;
                        bindings.push(ui::Binding {
                            property: p.id,
                            function: binding(self.env, self.output, e, Some(p.ty.clone()), args)?
                                .0,
                        });
                    }
                    let mut events = BTreeSet::new();
                    for (property, event, target) in &n.twoway {
                        if !events.insert(event) {
                            return Err("duplicate UI event or binding".into());
                        }
                        let p = c
                            .properties
                            .iter()
                            .find(|p| p.name == *property)
                            .ok_or("unknown bound property")?;
                        let e = c
                            .events
                            .iter()
                            .find(|e| e.name == *event)
                            .ok_or("unknown binding event")?;
                        if e.args.len() != 1 || e.args.first() != Some(&p.ty) {
                            return Err(
                                "binding event must carry one matching property value".into()
                            );
                        }
                        let id = setter(self.env, self.output, target, p.ty.clone())?;
                        listeners.push(ui::Listener {
                            event: e.id,
                            handler: id,
                            arguments: None,
                            guards: vec![],
                        });
                    }
                    for (name, handler, arguments, path) in &n.events {
                        let event = c
                            .events
                            .iter()
                            .find(|e| e.name == *name)
                            .ok_or("unknown event")?;
                        let mut listener = event_listener(
                            self.env,
                            self.output,
                            event.id,
                            &event.args,
                            handler,
                            arguments.as_deref(),
                            args,
                        )?;
                        listener.guards = path.iter().map(|(i, yes)| (guards[i], *yes)).collect();
                        listeners.push(listener);
                    }
                    if !n.children.is_empty() {
                        let default = c
                            .slots
                            .iter()
                            .find(|s| s.name == "content")
                            .or_else(|| c.slots.first())
                            .ok_or("component has no slots")?
                            .id;
                        next_dest = Some((Dest::Host(component), default));
                    }
                }
            }
        }
        // Transparent controls propagate their chosen incoming slot to their children.
        if matches!(
            &kind,
            ui::NodeKind::If(_) | ui::NodeKind::Else | ui::NodeKind::For { .. }
        ) {
            if let (Some((d, _)), Some(s)) = (dest, slot) {
                next_dest = Some((d, s));
            }
        }
        let is_if = matches!(&kind, ui::NodeKind::If(_));
        self.nodes.push(ui::Node {
            component,
            sensitive: n.sensitive,
            parent,
            slot,
            bindings,
            listeners,
            kind,
        });
        Ok((index, next_dest, child_args, is_if))
    }
}

// Generics are a compiler-only feature: the VM sees ordinary, concrete functions.
// A bounded specialization worklist also permits recursive calls to the same
// specialization without recursively expanding the compiler's call stack.
/// Replaces generic type parameters within `t` (`&Type`) using `bindings` (`&BTreeMap<String,
/// Type>`).
///
/// Returns a new `Type` with recursively substituted aggregate elements and generic arguments;
/// leaves unrelated types unchanged.
fn substitute(t: &Type, bindings: &BTreeMap<String, Type>) -> Type {
    enum Step<'a> {
        Visit(&'a Type),
        Array(u64),
        Slice,
        Optional,
        Map,
        Tuple(usize),
        Generic(String, usize),
    }
    let mut pending = vec![Step::Visit(t)];
    let mut output = Vec::<Type>::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Visit(ty) => match ty {
                Type::Struct(n, f) if f.is_empty() && bindings.contains_key(n) => {
                    output.push(bindings[n].clone());
                }
                Type::Struct(n, f)
                    if f.first()
                        .is_some_and(|(key, _)| key.starts_with("_nexa_arg_")) =>
                {
                    pending.push(Step::Generic(n.clone(), f.len()));
                    pending.extend(f.iter().rev().map(|(_, ty)| Step::Visit(ty)));
                }
                Type::Array(n, e) => {
                    pending.push(Step::Array(*n));
                    pending.push(Step::Visit(e));
                }
                Type::Slice(e) => {
                    pending.push(Step::Slice);
                    pending.push(Step::Visit(e));
                }
                Type::Optional(e) => {
                    pending.push(Step::Optional);
                    pending.push(Step::Visit(e));
                }
                Type::Map(k, v) => {
                    pending.push(Step::Map);
                    pending.push(Step::Visit(v));
                    pending.push(Step::Visit(k));
                }
                Type::Tuple(ts) => {
                    pending.push(Step::Tuple(ts.len()));
                    pending.extend(ts.iter().rev().map(Step::Visit));
                }
                _ => output.push(ty.clone()),
            },
            Step::Array(count) => {
                let ty = output.pop().expect("type stack");
                output.push(Type::Array(count, Arc::new(ty)));
            }
            Step::Slice => {
                let ty = output.pop().expect("type stack");
                output.push(Type::Slice(Arc::new(ty)));
            }
            Step::Optional => {
                let ty = output.pop().expect("type stack");
                output.push(Type::Optional(Arc::new(ty)));
            }
            Step::Map => {
                let value = output.pop().expect("type stack");
                let key = output.pop().expect("type stack");
                output.push(Type::Map(Arc::new(key), Arc::new(value)));
            }
            Step::Tuple(len) => {
                let begin = output.len() - len;
                let fields = output.split_off(begin);
                output.push(Type::Tuple(fields.into()));
            }
            Step::Generic(name, len) => {
                let begin = output.len() - len;
                let args = output.split_off(begin);
                output.push(type_exports::application(name, args));
            }
        }
    }
    output.pop().expect("type stack")
}
/**
 * Whether a type has more than TYPE_PARTS_GUARD parts or is nested deeper than
 * `max_depth` levels. Type arguments are limited to 256 levels, because a
 * generic that calls itself with a larger type, such as `F[T[]]` inside
 * `F[T]`, would otherwise be specialized forever.
 */
fn exceeds_type_limit(ty: &Type, max_depth: usize) -> bool {
    let mut pending = vec![(ty, 1usize)];
    let mut parts = 0usize;
    while let Some((ty, depth)) = pending.pop() {
        parts += 1;
        if depth > max_depth || parts > limits::TYPE_PARTS_GUARD {
            return true;
        }
        let depth = depth + 1;
        match ty {
            Type::Slice(t) | Type::Optional(t) | Type::Array(_, t) => pending.push((t, depth)),
            Type::Map(key, value) => pending.extend([(&**key, depth), (&**value, depth)]),
            Type::Tuple(types) => pending.extend(types.iter().map(|t| (t, depth))),
            Type::Struct(_, fields) => pending.extend(fields.iter().map(|(_, t)| (t, depth))),
            _ => {}
        }
    }
    false
}

/**
 * Produces an internal specialization name from generic function `name` and
 * concrete `types`, using their encoded type key.
 */
fn generic_symbol(name: &str, types: &[Type]) -> String {
    format!(
        "_nexa_generic_{}",
        Id::symbol(name, &binary::type_key(types))
    )
}
/// Takes the most recently completed children in source order.
fn take_exprs(out: &mut Vec<Expr>, count: usize) -> Result<Vec<Expr>> {
    let start = out
        .len()
        .checked_sub(count)
        .ok_or("specialization expression stack")?;
    Ok(out.split_off(start))
}

/// Generic specialization worklist and the type environment used to resolve concrete instances.
struct Specializer<'a> {
    types: &'a BTreeMap<String, Type>,
    templates: BTreeMap<String, Decl>,
    generic_struct_event_params: &'a BTreeMap<String, Vec<(String, String)>>,
    public_types: &'a BTreeSet<String>,
    struct_event_templates: &'a BTreeMap<String, Vec<nexa::execution::StructEvent>>,
    generic_event_methods: BTreeMap<String, Vec<Decl>>,
    struct_events: &'a mut Vec<nexa::execution::StructEvents>,
    methods: BTreeMap<String, Signature>,
    #[allow(clippy::type_complexity)]
    interfaces: &'a BTreeMap<String, Vec<(String, Vec<Type>, Option<Type>)>>,
    instances: Vec<(String, Vec<Type>, String)>,
    queue: Vec<(Decl, BTreeMap<String, Type>)>,
    libs: &'a BTreeMap<String, Module>,
    registry: &'a contracts::Registry,
    nsi_functions: &'a BTreeMap<String, NsiFunction>,
    nsi_events: &'a BTreeMap<String, NsiEvent>,
    dynlib_functions: &'a BTreeMap<String, DynFunction>,
    aliases: &'a BTreeMap<String, String>,
    constants: &'a BTreeMap<String, Value>,
    functions: BTreeMap<String, (Id, Signature)>,
    async_ids: BTreeSet<Id>,
    states: BTreeMap<String, (u64, Type)>,
    names: BTreeMap<String, Type>,
    component_functions: BTreeMap<String, (Id, Signature)>,
    component_async: BTreeSet<Id>,
    computed: BTreeMap<String, Expr>,
    asynchronous: bool,
}
impl Specializer<'_> {
    // Register the existing concrete record identity and specialize its event
    // signatures and receiver methods with the same explicit type arguments.
    // Called before code generation; no template reaches the runtime.
    fn register_struct_events(&mut self, ty: &Type) -> Result<()> {
        if self.generic_struct_event_params.is_empty() {
            return Ok(());
        }
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            match ty {
                Type::Struct(_, fields)
                    if fields
                        .first()
                        .is_some_and(|(key, _)| key.starts_with("_nexa_arg_")) =>
                {
                    self.register_concrete_struct_events(ty)?;
                    pending.extend(fields.iter().rev().map(|(_, ty)| ty));
                }
                Type::Array(_, element) | Type::Slice(element) | Type::Optional(element) => {
                    pending.push(element)
                }
                Type::Map(key, value) => {
                    pending.push(value);
                    pending.push(key);
                }
                Type::Tuple(elements) => pending.extend(elements.iter().rev()),
                _ => {}
            }
        }
        Ok(())
    }

    #[cfg(any(feature = "without-generics", feature = "without-events-struct"))]
    fn register_concrete_struct_events(&mut self, ty: &Type) -> Result<()> {
        Err("feature disabled by compiler profile: generic struct events".into())
    }
    #[cfg(not(any(feature = "without-generics", feature = "without-events-struct")))]
    fn register_concrete_struct_events(&mut self, ty: &Type) -> Result<()> {
        let Type::Struct(name, _) = ty else {
            return Ok(());
        };
        let Some(params) = self.generic_struct_event_params.get(name) else {
            return Ok(());
        };
        let Some(args) = type_exports::arguments(ty) else {
            return Ok(());
        };
        let owner = resolve_type(ty, self.types, &mut vec![])?;
        if self.struct_events.iter().any(|group| group.owner == owner) {
            return Ok(());
        }
        let Type::Struct(nominal, _) = &owner else {
            return Err("invalid specialized event owner".into());
        };
        let args = args
            .iter()
            .map(|arg| resolve_type(arg, self.types, &mut vec![]))
            .collect::<Result<Vec<_>>>()?;
        let bindings: BTreeMap<_, _> = params
            .iter()
            .map(|(n, _)| n.clone())
            .zip(args.iter().cloned())
            .collect();
        let specialization = if self.public_types.contains(name) {
            let Some(Type::Struct(template, _)) = self.types.get(name) else {
                return Err("missing public generic struct template".into());
            };
            Some(nexa::execution::StructEventSpecialization {
                template: template.clone(),
                args,
            })
        } else {
            None
        };
        let events = self
            .struct_event_templates
            .get(name)
            .ok_or("missing generic struct event template")?
            .iter()
            .map(|event| {
                let args = event
                    .args
                    .iter()
                    .map(|arg| resolve_type(&substitute(arg, &bindings), self.types, &mut vec![]))
                    .collect::<Result<Vec<_>>>()?;
                Ok(nexa::execution::StructEvent {
                    name: event.name.clone(),
                    exported: event.exported,
                    args,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let nominal = nominal.clone();
        self.struct_events.push(nexa::execution::StructEvents {
            owner,
            events,
            specialization,
        });
        // Record the group before queueing bodies, so a recursive use of the
        // same concrete receiver cannot schedule another method specialization.
        for mut d in self
            .generic_event_methods
            .get(name)
            .cloned()
            .unwrap_or_default()
        {
            let method = d.method.as_ref().ok_or("missing generic struct method")?;
            d.name = method_name(&nominal, method);
            d.generic.clear();
            for (_, t) in &mut d.params {
                *t = substitute(t, &bindings);
            }
            if let Some(t) = &mut d.result {
                *t = substitute(t, &bindings);
            }
            if self.functions.len() >= limits::SPECIALIZATION_GUARD {
                return Err("specialized function limit".into());
            }
            let sig = signature(&d, self.types)?;
            let id = Id::symbol("function", &d.name);
            if self
                .functions
                .insert(d.name.clone(), (id, sig.clone()))
                .is_some()
            {
                return Err("duplicate specialized struct method".into());
            }
            if d.asynchronous {
                self.async_ids.insert(id);
            } else {
                self.methods.insert(d.name.clone(), sig);
            }
            self.queue.push((d, bindings.clone()));
        }
        Ok(())
    }

    // Reuse the actual expression generator for type probing. The temporary
    // instructions and import tables are never emitted into the program.
    /// Infers the result type of expression `e` (`&Expr`) using an isolated temporary bytecode
    /// generator.
    ///
    /// Returns `Result<Option<Type>>`; `None` also covers disabled probing when no templates
    /// exist. Propagates expression and local-limit errors. Temporary code and import metadata
    /// are discarded.
    fn probe(&self, e: &Expr) -> Result<Option<Type>> {
        if self.templates.is_empty() {
            return Ok(None);
        }
        let mut functions = self.functions.clone();
        functions.extend(self.component_functions.clone());
        let mut async_ids = self.async_ids.clone();
        async_ids.extend(self.component_async.iter().copied());
        let mut imports = vec![];
        let mut hosts = vec![];
        let mut slice_helpers = vec![];
        let readonly = BTreeSet::new();
        let mut env = Env {
            disabled_features: &[],
            events: &[],
            module_events: &[],
            struct_events: &[],
            constants: self.constants,
            functions: &functions,
            async_ids: &async_ids,
            states: &self.states,
            libraries: self.libs,
            allowed: self.aliases,
            imports: &mut imports,
            slice_helpers: &mut slice_helpers,
            registry: self.registry,
            nsi_functions: self.nsi_functions,
            nsi_events: self.nsi_events,
            dynlib_functions: self.dynlib_functions,
            hosts: &mut hosts,
            computed: &self.computed,
            types: self.types,
            readonly: &readonly,
            owner: None,
            jit_blocks: &[],
            jit_used: &Default::default(),
        };
        let mut g = Generator {
            env: &mut env,
            local_nsi_functions: BTreeMap::new(),
            local_nsi_events: BTreeMap::new(),
            instance_names: BTreeSet::new(),
            nested_instances: BTreeMap::new(),
            nested_method_paths: BTreeSet::new(),
            nested_assignment_root: None,
            names: self
                .names
                .iter()
                .enumerate()
                .map(|(i, (n, t))| (n.clone(), (i as u64, t.clone())))
                .collect(),
            constants: BTreeMap::new(),
            locals: self.names.values().cloned().collect(),
            code: vec![],
            loop_regions: vec![],
            result: None,
            pure: false,
            asynchronous: self.asynchronous,
            expanding: vec![],
            replay: None,
            control: vec![],
            jit_open: false,
            jit_whole: false,
        };
        g.expr(e)
    }

    /// Infers concrete type arguments for template `name` (`&str`) from call expressions `args`
    /// (`&[Expr]`).
    ///
    /// Returns `Result<Vec<Type>>` in generic parameter order. Rejects unknown templates, wrong
    /// arity, void arguments, conflicting or missing inferred types and incompatible type
    /// patterns.
    // Currently without a caller.
    #[allow(dead_code)]
    fn infer(&self, name: &str, args: &[Expr]) -> Result<Vec<Type>> {
        let d = self.templates.get(name).ok_or("unknown generic function")?;
        if args.len() != d.params.len() {
            return Err("generic argument count".into());
        }
        let params = d
            .generic
            .iter()
            .map(|(n, _)| n.clone())
            .collect::<BTreeSet<_>>();
        /// Matches generic `pattern` (`&Type`) against `actual` (`&Type`) using parameter names
        /// `params` (`&BTreeSet<String>`) and declared `types` (`&BTreeMap<String, Type>`).
        /// Records inferred bindings in `out` (`&mut BTreeMap<String, Type>`).
        ///
        /// Returns `Result<()>`; rejects conflicting bindings and incompatible or unresolved
        /// types. Earlier inferred bindings may remain on error.
        fn unify(
            pattern: &Type,
            actual: &Type,
            params: &BTreeSet<String>,
            out: &mut BTreeMap<String, Type>,
            types: &BTreeMap<String, Type>,
        ) -> Result<()> {
            let mut work = vec![(pattern, actual)];
            while let Some((pattern, actual)) = work.pop() {
                match (pattern, actual) {
                    (Type::Struct(n, f), _) if f.is_empty() && params.contains(n) => {
                        if let Some(old) = out.get(n) {
                            if old != actual {
                                return Err(format!("conflicting inferred type for {n}"));
                            }
                        } else {
                            out.insert(n.clone(), actual.clone());
                        }
                    }
                    (Type::Array(n, a), Type::Array(m, b)) if n == m => {
                        work.push((a.as_ref(), b.as_ref()))
                    }
                    (Type::Slice(a), Type::Slice(b)) | (Type::Optional(a), Type::Optional(b)) => {
                        work.push((a.as_ref(), b.as_ref()))
                    }
                    (Type::Map(ak, av), Type::Map(bk, bv)) => {
                        work.push((av.as_ref(), bv.as_ref()));
                        work.push((ak.as_ref(), bk.as_ref()));
                    }
                    (Type::Tuple(a), Type::Tuple(b)) if a.len() == b.len() => {
                        for (a, b) in a.iter().zip(b.iter()).rev() {
                            work.push((a, b));
                        }
                    }
                    _ => {
                        let expected = resolve_type(&substitute(pattern, out), types, &mut vec![])?;
                        if &expected != actual {
                            return Err("generic argument type mismatch".into());
                        }
                    }
                }
            }
            Ok(())
        }
        let mut inferred = BTreeMap::new();
        for ((_, pattern), arg) in d.params.iter().zip(args) {
            let actual = self.probe(arg)?.ok_or("void generic argument")?;
            unify(pattern, &actual, &params, &mut inferred, self.types)?;
        }
        d.generic
            .iter()
            .map(|(n, _)| {
                inferred
                    .remove(n)
                    .ok_or_else(|| format!("cannot infer {n}; specify type arguments"))
            })
            .collect()
    }

    /// Gets or creates a specialization of template `name` (`&str`) for concrete `ts`
    /// (`Vec<Type>`).
    ///
    /// Returns `Result<String>` with its generated name. Validates arity, constraints,
    /// interface method signatures, identifier collisions and specialization limits; registers
    /// the instance and queues its body for later expansion. May modify instance metadata
    /// before a later error.
    #[cfg(feature = "without-generics")]
    fn instantiate(&mut self, name: &str, ts: Vec<Type>) -> Result<String> {
        Err("feature disabled by compiler profile: generics".into())
    }
    #[cfg(not(feature = "without-generics"))]
    fn instantiate(&mut self, name: &str, ts: Vec<Type>) -> Result<String> {
        if let Some((_, _, n)) = self
            .instances
            .iter()
            .find(|(n, t, _)| n == name && t == &ts)
        {
            return Ok(n.clone());
        }
        let mut d = self
            .templates
            .get(name)
            .cloned()
            .ok_or_else(|| format!("unknown generic function {name}"))?;
        if d.generic.len() != ts.len() {
            return Err("generic argument count".into());
        }
        if ts.iter().any(|ty| exceeds_type_limit(ty, 256)) {
            return Err(format!(
                "generic instantiation of {name} does not end or its type is too large"
            ));
        }
        if self.functions.len() >= limits::SPECIALIZATION_GUARD {
            return Err("specialized function limit".into());
        }
        let mut bindings = BTreeMap::new();
        for ((n, constraint), t) in d.generic.iter().zip(&ts) {
            match constraint.as_str() {
                "any" => {}
                "numeric" if data_ops::numeric(t) => {}
                "comparable" if t.key() => {}
                "numeric" | "comparable" => {
                    return Err(format!(
                        "type {} does not satisfy {constraint}",
                        written(t, 0)
                    ))
                }
                other => {
                    let methods = self
                        .interfaces
                        .get(other)
                        .ok_or_else(|| format!("unknown interface {other}"))?;
                    if !methods.is_empty() {
                        let Type::Struct(ty, _) = t else {
                            return Err(format!("type {} does not satisfy {other}", written(t, 0)));
                        };
                        for (m, args, result) in methods {
                            let sig = self
                                .methods
                                .get(&method_name(ty, m))
                                .ok_or_else(|| format!("missing interface method {ty}.{m}"))?;
                            let expected = Signature {
                                args: std::iter::once(t.clone())
                                    .chain(args.iter().cloned())
                                    .collect(),
                                result: result.clone(),
                            };
                            if sig != &expected {
                                return Err(format!(
                                    "interface method signature mismatch {ty}.{m}"
                                ));
                            }
                        }
                    }
                }
            }
            bindings.insert(n.clone(), t.clone());
        }
        let generated = generic_symbol(name, &ts);
        if self.instances.iter().any(|(_, _, n)| n == &generated) {
            return Err("generic function ID collision".into());
        }
        // Register the instance before expanding its body so recursive calls reuse the same specialization.
        self.instances
            .push((name.to_owned(), ts, generated.clone()));
        d.name = generated.clone();
        d.generic.clear();
        for (_, t) in &mut d.params {
            *t = substitute(t, &bindings);
        }
        if let Some(t) = &mut d.result {
            *t = substitute(t, &bindings);
        }
        let id = Id::symbol("function", &generated);
        let sig = signature(&d, self.types)?;
        self.functions.insert(generated.clone(), (id, sig));
        if d.asynchronous {
            self.async_ids.insert(id);
        }
        self.queue.push((d, bindings));
        Ok(generated)
    }

    /// Rewrites generic calls and type references in expression `e` (`&mut Expr`) using
    /// `bindings` (`&BTreeMap<String, Type>`).
    ///
    /// Returns `Result<()>`; resolves explicit or inferred arguments, creates local
    /// specializations and checks imported specializations. Rewrites expressions in post-order
    /// with a heap-backed worklist; failures may leave partial rewrites.
    fn expr(&mut self, e: &mut Expr, bindings: &BTreeMap<String, Type>) -> Result<()> {
        enum Work {
            Visit(Expr),
            GenericCall(String, Vec<Type>, usize),
            Call(Option<String>, String, usize),
            Method(String, usize),
            Tuple(usize),
            Text(usize),
            Await,
            Unary(&'static str),
            Binary(&'static str),
            Choice,
            Field(String),
            Index,
            SliceEnd,
            AppendSpread,
            Aggregate(Type, usize),
            Record(Type, Vec<String>),
        }
        // Move nodes rather than recursively cloning or borrowing mutable children
        // while their parents are pending. Assembly is strictly post-order.
        let root = std::mem::replace(e, Expr::Name(String::new()));
        let mut pending = vec![Work::Visit(root)];
        let mut results = Vec::<Expr>::new();
        while let Some(step) = pending.pop() {
            match step {
                Work::Visit(node) => match node {
                    Expr::GenericCall(name, ts, args) => {
                        pending.push(Work::GenericCall(name, ts, args.len()));
                        pending.extend(args.into_iter().rev().map(Work::Visit));
                    }
                    Expr::Call(alias, name, args) => {
                        pending.push(Work::Call(alias, name, args.len()));
                        pending.extend(args.into_iter().rev().map(Work::Visit));
                    }
                    Expr::Method(receiver, name, args) => {
                        pending.push(Work::Method(name, args.len()));
                        pending.extend(args.into_iter().rev().map(Work::Visit));
                        pending.push(Work::Visit(*receiver));
                    }
                    Expr::Tuple(args) => {
                        pending.push(Work::Tuple(args.len()));
                        pending.extend(args.into_iter().rev().map(Work::Visit));
                    }
                    Expr::Text(args) => {
                        pending.push(Work::Text(args.len()));
                        pending.extend(args.into_iter().rev().map(Work::Visit));
                    }
                    Expr::Aggregate(t, args) => {
                        pending.push(Work::Aggregate(t, args.len()));
                        pending.extend(args.into_iter().rev().map(Work::Visit));
                    }
                    Expr::Record(ty, fields) => {
                        let (names, args): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
                        pending.push(Work::Record(ty, names));
                        pending.extend(args.into_iter().rev().map(Work::Visit));
                    }
                    Expr::Await(e) => {
                        pending.push(Work::Await);
                        pending.push(Work::Visit(*e));
                    }
                    Expr::Unary(op, e) => {
                        pending.push(Work::Unary(op));
                        pending.push(Work::Visit(*e));
                    }
                    Expr::Binary(op, a, b) => {
                        pending.push(Work::Binary(op));
                        pending.push(Work::Visit(*b));
                        pending.push(Work::Visit(*a));
                    }
                    Expr::Choice(c, a, b) => {
                        pending.push(Work::Choice);
                        pending.push(Work::Visit(*b));
                        pending.push(Work::Visit(*a));
                        pending.push(Work::Visit(*c));
                    }
                    Expr::Field(receiver, name) => {
                        pending.push(Work::Field(name));
                        pending.push(Work::Visit(*receiver));
                    }
                    Expr::Index(a, b) => {
                        pending.push(Work::Index);
                        pending.push(Work::Visit(*b));
                        pending.push(Work::Visit(*a));
                    }
                    Expr::SliceEnd(a, b) => {
                        pending.push(Work::SliceEnd);
                        pending.push(Work::Visit(*b));
                        pending.push(Work::Visit(*a));
                    }
                    Expr::AppendSpread(a, b) => {
                        pending.push(Work::AppendSpread);
                        pending.push(Work::Visit(*b));
                        pending.push(Work::Visit(*a));
                    }
                    Expr::None(t) => results.push(Expr::None(substitute(&t, bindings))),
                    leaf => results.push(leaf),
                },
                Work::GenericCall(name, ts, count) => {
                    let args = take_exprs(&mut results, count)?;
                    let mut types = Vec::new();
                    for ty in &ts {
                        let ty = substitute(ty, bindings);
                        self.register_struct_events(&ty)?;
                        types.push(resolve_type(&ty, self.types, &mut vec![])?);
                    }
                    if name
                        .split_once('.')
                        .and_then(|(a, n)| {
                            self.aliases.get(a).and_then(|p| stdlib::typed_named(p, n))
                        })
                        .is_some()
                    {
                        results.push(Expr::GenericCall(name, types, args));
                    } else if self.types.get(&name).is_some_and(type_exports::is_template) {
                        let application = type_exports::application(name, types);
                        self.register_struct_events(&application)?;
                        let t = resolve_type(&application, self.types, &mut vec![])?;
                        results.push(Expr::Aggregate(t, args));
                    } else if let Some((alias, symbol)) = name.split_once('.') {
                        let path = self
                            .aliases
                            .get(alias)
                            .ok_or("undeclared generic library import")?;
                        let lib = self
                            .libs
                            .get(path)
                            .ok_or("generic function requires a library")?;
                        let generated = generic_symbol(symbol, &types);
                        if lib.default_function_export(&generated).is_none() {
                            return Err(format!("library specialization unavailable: {name}"));
                        }
                        results.push(Expr::Call(Some(alias.to_owned()), generated, args));
                    } else {
                        // Checked here, while the function still has its written name.
                        if self
                            .templates
                            .get(&name)
                            .is_some_and(|d| d.params.len() != args.len())
                        {
                            return Err(format!("argument count for {name}"));
                        }
                        let name = self.instantiate(&name, types)?;
                        results.push(Expr::Call(None, name, args));
                    }
                }
                Work::Call(alias, name, count) => {
                    let args = take_exprs(&mut results, count)?;
                    if alias.is_none() && self.templates.contains_key(&name) {
                        return Err(format!(
                            "generic function {name} requires explicit type arguments"
                        ));
                    }
                    results.push(Expr::Call(alias, name, args));
                }
                Work::Method(name, count) => {
                    let mut children = take_exprs(&mut results, count + 1)?;
                    let receiver = children.remove(0);
                    results.push(Expr::Method(Box::new(receiver), name, children));
                }
                Work::Tuple(count) => {
                    let args = take_exprs(&mut results, count)?;
                    results.push(Expr::Tuple(args));
                }
                Work::Text(count) => {
                    let args = take_exprs(&mut results, count)?;
                    results.push(Expr::Text(args));
                }
                Work::Aggregate(t, count) => {
                    let args = take_exprs(&mut results, count)?;
                    results.push(Expr::Aggregate(substitute(&t, bindings), args));
                }
                Work::Record(ty, names) => {
                    let args = take_exprs(&mut results, names.len())?;
                    // Only type arguments can mention a generic parameter.
                    let ty = match ty {
                        Type::Struct(_, ref a) if a.is_empty() => ty,
                        _ => substitute(&ty, bindings),
                    };
                    results.push(Expr::Record(ty, names.into_iter().zip(args).collect()));
                }
                Work::Await => {
                    let child = results.pop().ok_or("specialization expression stack")?;
                    results.push(Expr::Await(Box::new(child)));
                }
                Work::Unary(op) => {
                    let child = results.pop().ok_or("specialization expression stack")?;
                    results.push(Expr::Unary(op, Box::new(child)));
                }
                Work::Field(name) => {
                    let child = results.pop().ok_or("specialization expression stack")?;
                    results.push(Expr::Field(Box::new(child), name));
                }
                Work::Binary(op) => {
                    let right = results.pop().ok_or("specialization expression stack")?;
                    let left = results.pop().ok_or("specialization expression stack")?;
                    results.push(Expr::Binary(op, Box::new(left), Box::new(right)));
                }
                Work::Index => {
                    let right = results.pop().ok_or("specialization expression stack")?;
                    let left = results.pop().ok_or("specialization expression stack")?;
                    results.push(Expr::Index(Box::new(left), Box::new(right)));
                }
                Work::SliceEnd => {
                    let right = results.pop().ok_or("specialization expression stack")?;
                    let left = results.pop().ok_or("specialization expression stack")?;
                    results.push(Expr::SliceEnd(Box::new(left), Box::new(right)));
                }
                Work::AppendSpread => {
                    let right = results.pop().ok_or("specialization expression stack")?;
                    let left = results.pop().ok_or("specialization expression stack")?;
                    results.push(Expr::AppendSpread(Box::new(left), Box::new(right)));
                }
                Work::Choice => {
                    let other = results.pop().ok_or("specialization expression stack")?;
                    let then = results.pop().ok_or("specialization expression stack")?;
                    let cond = results.pop().ok_or("specialization expression stack")?;
                    results.push(Expr::Choice(
                        Box::new(cond),
                        Box::new(then),
                        Box::new(other),
                    ));
                }
            }
        }
        if results.len() != 1 {
            return Err("specialization expression stack".into());
        }
        *e = results.pop().unwrap();
        Ok(())
    }

    /// Rewrites generic expressions in statement slice `body` (`&mut [Stmt]`) using `bindings`
    /// (`&BTreeMap<String, Type>`).
    ///
    /// Returns `Result<()>`; tracks inferred local and range-variable types, restoring the
    /// enclosing name table on successful completion. Propagates specialization and local-limit
    /// errors; partial AST and name-table changes may remain on failure.
    fn block(&mut self, body: &mut [Statement], bindings: &BTreeMap<String, Type>) -> Result<()> {
        let mut at = At::default();
        self.statements(body, bindings, &mut at)
            .map_err(|error| at.locate(error))
    }
    /// The work of `block`; `at` follows the statement being rewritten.
    fn statements(
        &mut self,
        body: &mut [Statement],
        bindings: &BTreeMap<String, Type>,
        at: &mut At,
    ) -> Result<()> {
        enum Work<'s> {
            Block(&'s mut [Statement]),
            Next(&'s mut [Statement]),
            Restore(BTreeMap<String, Type>),
            Labels(&'s mut [Expr]),
            LoopCondition(&'s mut Expr),
            Condition(At, &'s mut Expr),
            Check,
        }
        let mut work = vec![Work::Block(body)];
        while let Some(step) = work.pop() {
            let s = match step {
                Work::Block(body) => {
                    work.push(Work::Restore(self.names.clone()));
                    work.push(Work::Next(body));
                    continue;
                }
                Work::Next(body) => {
                    let Some((stmt, rest)) = body.split_first_mut() else {
                        continue;
                    };
                    if !rest.is_empty() {
                        work.push(Work::Next(rest));
                    }
                    work.push(Work::Check);
                    *at = stmt.at;
                    &mut stmt.what
                }
                Work::Restore(names) => {
                    self.names = names;
                    continue;
                }
                Work::LoopCondition(condition) => {
                    self.expr(condition, bindings)?;
                    continue;
                }
                Work::Condition(from, condition) => {
                    *at = from;
                    self.expr(condition, bindings)?;
                    continue;
                }
                Work::Labels(labels) => {
                    for label in labels {
                        self.expr(label, bindings)?;
                    }
                    continue;
                }
                Work::Check => {
                    continue;
                }
            };
            match s {
                Stmt::Break | Stmt::Continue | Stmt::InlineOpcode(_) => {}
                Stmt::Registry(functions, events) => {
                    for contract in functions.values_mut() {
                        for t in contract
                            .signature
                            .args
                            .iter_mut()
                            .chain(contract.signature.result.iter_mut())
                        {
                            *t = substitute(t, bindings);
                        }
                    }
                    for contract in events.values_mut() {
                        for t in &mut contract.args {
                            *t = substitute(t, bindings);
                        }
                    }
                }
                Stmt::InstanceSubscribe(_, _, handler) => {
                    if let Some(template) = self.templates.get(handler) {
                        let types = template
                            .generic
                            .iter()
                            .map(|(name, _)| {
                                bindings.get(name).cloned().ok_or_else(|| {
                                    format!("missing event handler type binding {name}")
                                })
                            })
                            .collect::<Result<Vec<_>>>()?;
                        *handler = self.instantiate(handler, types)?;
                    }
                }
                Stmt::Emit(_, args) | Stmt::InstanceEmit(_, _, args) => {
                    for arg in args {
                        self.expr(arg, bindings)?;
                    }
                }
                Stmt::Const(n, t, e) => {
                    if let Some(t) = t {
                        *t = substitute(t, bindings);
                    }
                    self.expr(e, bindings)?;
                    let ty = if let Some(t) = t {
                        resolve_type(t, self.types, &mut vec![]).ok()
                    } else {
                        self.probe(e).ok().flatten()
                    };
                    if let Some(ty) = ty {
                        self.names.insert(n.clone(), ty);
                    }
                }
                Stmt::Let(n, t, e) => {
                    *t = substitute(t, bindings);
                    self.register_struct_events(t)?;
                    if let Some(e) = e {
                        self.expr(e, bindings)?;
                    }
                    if let Ok(t) = resolve_local_type(t, self.types) {
                        self.names.insert(n.clone(), t);
                    }
                }
                Stmt::MultiLet(ns, e) => {
                    self.expr(e, bindings)?;
                    for (n, t) in ns {
                        *t = substitute(t, bindings);
                        if n != "_" {
                            self.register_struct_events(t)?;
                            if let Ok(t) = resolve_local_type(t, self.types) {
                                self.names.insert(n.clone(), t);
                            }
                        }
                    }
                }
                Stmt::MultiSet(_, e) | Stmt::Defer(e) | Stmt::Set(_, e) | Stmt::Eval(e) => {
                    self.expr(e, bindings)?
                }
                Stmt::Assign(a, b) => {
                    self.expr(a, bindings)?;
                    self.expr(b, bindings)?;
                }
                Stmt::Return(e) => {
                    if let Some(e) = e {
                        self.expr(e, bindings)?;
                    }
                }
                Stmt::If(branches, otherwise) => {
                    work.push(Work::Block(otherwise));
                    for (from, condition, body) in branches.iter_mut().rev() {
                        work.push(Work::Block(body));
                        work.push(Work::Condition(*from, condition));
                    }
                }
                Stmt::Loop(init, condition, post, body, _) => {
                    work.push(Work::Restore(self.names.clone()));
                    work.push(Work::Block(post));
                    work.push(Work::Block(body));
                    work.push(Work::LoopCondition(condition));
                    work.push(Work::Next(init));
                }
                Stmt::Range(ns, e, body) => {
                    self.expr(e, bindings)?;
                    let before = self.names.clone();
                    for (n, t) in ns {
                        *t = substitute(t, bindings);
                        if n != "_" {
                            self.register_struct_events(t)?;
                            if let Ok(t) = resolve_local_type(t, self.types) {
                                self.names.insert(n.clone(), t);
                            }
                        }
                    }
                    work.push(Work::Restore(before));
                    work.push(Work::Block(body));
                }
                Stmt::Switch(e, cases, default) => {
                    self.expr(e, bindings)?;
                    work.push(Work::Block(default));
                    for (labels, body) in cases.iter_mut().rev() {
                        work.push(Work::Block(body));
                        work.push(Work::Labels(labels));
                    }
                }
            }
        }
        Ok(())
    }

    /// Processes function declaration `d` (`&mut Decl`) for specialization with `bindings`
    /// (`&BTreeMap<String, Type>`).
    ///
    /// Returns `Result<()>`; resets the local inference table from resolved parameter types,
    /// sets the asynchronous context and rewrites the body. Propagates type-resolution and
    /// specialization errors.
    fn declaration(&mut self, d: &mut Decl, bindings: &BTreeMap<String, Type>) -> Result<()> {
        self.names.clear();
        for (n, t) in &d.params {
            self.register_struct_events(t)?;
            self.names
                .insert(n.clone(), resolve_type(t, self.types, &mut vec![])?);
        }
        if let Some(t) = &d.result {
            self.register_struct_events(t)?;
        }
        self.asynchronous = d.asynchronous;
        self.block(&mut d.body, bindings)
    }

    /// Rewrites generic expressions throughout UI node `n` (`&mut UiNode`) using `bindings`
    /// (`&BTreeMap<String, Type>`).
    ///
    /// Returns `Result<()>`; traverses properties, two-way bindings, conditions, event
    /// arguments and descendants. Propagates specialization errors, possibly after partial AST
    /// changes.
    fn node(&mut self, n: &mut UiNode, bindings: &BTreeMap<String, Type>) -> Result<()> {
        let mut at = n.at;
        self.view(n, bindings, &mut at)
            .map_err(|error| at.locate(error))
    }
    /// The work of `node`; `at` follows the element being rewritten.
    fn view(
        &mut self,
        n: &mut UiNode,
        bindings: &BTreeMap<String, Type>,
        at: &mut At,
    ) -> Result<()> {
        let mut pending = vec![n];
        while let Some(node) = pending.pop() {
            *at = node.at;
            for (_, e) in &mut node.properties {
                self.expr(e, bindings)?;
            }
            for (_, _, e) in &mut node.twoway {
                self.expr(e, bindings)?;
            }
            for e in &mut node.conditions {
                self.expr(e, bindings)?;
            }
            for (_, _, arguments, _) in &mut node.events {
                if let Some(args) = arguments {
                    for e in args {
                        self.expr(e, bindings)?;
                    }
                }
            }
            pending.extend(node.children.iter_mut().rev());
        }
        Ok(())
    }
}

/// Lowers generic declarations in `ast` (`&mut Ast`) into concrete functions using `types`
/// (`&BTreeMap<String, Type>`), dependencies `libs` (`&BTreeMap<String, Module>`), `registry`
/// (`&contracts::Registry`) and `constants` (`&BTreeMap<String, Value>`).
///
/// Returns `Result<()>`; validates templates and methods, rewrites global/component expressions
/// and drains a bounded specialization queue. Rejects duplicate declarations, invalid
/// constraints, unavailable specializations and resource violations. The AST may be partially
/// modified on failure.
fn specialize(
    ast: &mut Ast,
    types: &BTreeMap<String, Type>,
    libs: &BTreeMap<String, Module>,
    registry: &contracts::Registry,
    constants: &BTreeMap<String, Value>,
    struct_events: &mut Vec<nexa::execution::StructEvents>,
) -> Result<()> {
    let mut interfaces = ast.interfaces.clone();
    interfaces.extend(ast.imported_interfaces.clone());
    for (name, methods) in &mut interfaces {
        if ["any", "numeric", "comparable"].contains(&name.as_str()) {
            return Err("duplicate or reserved interface name".into());
        }
        for (_, args, result) in methods {
            for t in args {
                *t = resolve_type(t, types, &mut vec![])?;
            }
            if let Some(t) = result {
                *t = resolve_type(t, types, &mut vec![])?;
            }
        }
    }
    let mut templates = BTreeMap::new();
    let mut generic_event_methods = BTreeMap::<String, Vec<Decl>>::new();
    let mut methods = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut concrete = vec![];
    for d in std::mem::take(&mut ast.functions) {
        if !names.insert(d.name.clone())
            || types.contains_key(&d.name)
            || interfaces.contains_key(&d.name)
            || ast.constants.iter().any(|(n, _, _)| n == &d.name)
            || ast.states.iter().any(|s| s.name == d.name)
            || ast.components.iter().any(|c| c.name == d.name)
        {
            return Err(d.at.locate(match &d.method {
                Some(method) => format!("duplicate method {method}"),
                None => format!("duplicate declaration {}", d.name),
            }));
        }
        if d.generic.is_empty() {
            if d.name.starts_with("_nexa_method_") {
                let sig = signature(&d, types)?;
                if !matches!(sig.args.first(), Some(Type::Struct(..))) {
                    return Err(d.at.locate("method requires a struct".into()));
                }
                if !d.asynchronous {
                    methods.insert(d.name.clone(), sig);
                }
            }
            concrete.push(d);
        } else if d.method.is_some() {
            let Some((_, Type::Struct(owner, _))) = d.params.first() else {
                return Err(d.at.locate("invalid generic struct receiver".into()));
            };
            let params = ast
                .generic_struct_event_params
                .get(owner)
                .ok_or("generic receiver methods require a local generic struct with events")?;
            if d.exported && !ast.public_types.contains(owner) {
                return Err("exported generic struct methods require a public struct".into());
            }
            if d.generic.len() != params.len()
                || d.generic
                    .iter()
                    .zip(params)
                    .any(|((n, c), (p, constraint))| n != p || (c != "any" && c != constraint))
            {
                return Err("generic receiver parameters must match the struct declaration".into());
            }
            generic_event_methods
                .entry(owner.clone())
                .or_default()
                .push(d);
        } else {
            if d.name == "Main"
                || d.generic.iter().any(|(n, c)| {
                    types.contains_key(n)
                        || interfaces.contains_key(n)
                        || (!["any", "numeric", "comparable"].contains(&c.as_str())
                            && !interfaces.contains_key(c))
                })
            {
                return Err("invalid generic declaration".into());
            }
            templates.insert(d.name.clone(), d);
        }
    }
    for path in ast.imports.values() {
        if let Some(lib) = libs.get(path) {
            for f in &lib.function_exports {
                if f.default && !f.asynchronous && f.name.starts_with("_nexa_method_") {
                    if let Some(old) = methods.insert(f.name.clone(), f.signature.clone()) {
                        if old != f.signature {
                            return Err("conflicting exported method signatures".into());
                        }
                    }
                }
            }
        }
    }
    let functions = concrete
        .iter()
        .map(|d| {
            Ok((
                d.name.clone(),
                (Id::symbol("function", &d.name), signature(d, types)?),
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let async_ids = concrete
        .iter()
        .filter(|d| d.asynchronous)
        .map(|d| Id::symbol("function", &d.name))
        .collect();
    let globals = ast
        .states
        .iter()
        .enumerate()
        .map(|(i, s)| {
            Ok((
                s.name.clone(),
                (i as u64, resolve_type(&s.ty, types, &mut vec![])?),
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let mut sp = Specializer {
        types,
        templates,
        generic_struct_event_params: &ast.generic_struct_event_params,
        public_types: &ast.public_types,
        struct_event_templates: &ast.struct_events,
        generic_event_methods,
        struct_events,
        methods,
        interfaces: &interfaces,
        instances: vec![],
        queue: vec![],
        libs,
        registry,
        nsi_functions: &ast.nsi_functions,
        nsi_events: &ast.nsi_events,
        dynlib_functions: &ast.dynlib_functions,
        aliases: &ast.imports,
        constants,
        functions,
        async_ids,
        states: globals.clone(),
        names: BTreeMap::new(),
        component_functions: BTreeMap::new(),
        component_async: BTreeSet::new(),
        computed: BTreeMap::new(),
        asynchronous: false,
    };
    let empty = BTreeMap::new();
    for (name, args) in &ast.specializations {
        // Like generic functions, library event owners and their methods are
        // published as explicit concrete specializations, not executable ASTs.
        if ast.public_types.contains(name) && ast.generic_struct_event_params.contains_key(name) {
            sp.register_struct_events(&type_exports::application(name.clone(), args.clone()))?;
            continue;
        }
        if !sp.templates.get(name).is_some_and(|d| d.exported) {
            return Err("specialization requires an exported generic function".into());
        }
        let mut ts = Vec::new();
        for ty in args {
            sp.register_struct_events(ty)?;
            ts.push(resolve_type(ty, types, &mut vec![])?);
        }
        sp.instantiate(name, ts)?;
    }
    // Register explicit state and function types before rewriting calls.
    for state in &ast.states {
        sp.register_struct_events(&state.ty)?;
    }
    for d in &concrete {
        for ty in d.params.iter().map(|(_, ty)| ty).chain(&d.result) {
            sp.register_struct_events(ty)
                .map_err(|error| d.at.locate(error))?;
        }
    }
    for d in &mut concrete {
        let at = d.at;
        sp.declaration(d, &empty)
            .map_err(|error| at.locate(error))?;
    }
    for c in &mut ast.components {
        sp.states = globals.clone();
        for (n, t) in &c.props {
            sp.states
                .insert(n.clone(), (0, resolve_type(t, types, &mut vec![])?));
        }
        for s in &c.states {
            sp.states.insert(
                s.name.clone(),
                (0, resolve_type(&s.ty, types, &mut vec![])?),
            );
        }
        sp.component_functions.clear();
        sp.component_async.clear();
        sp.computed = c.computed.clone();
        for d in &c.functions {
            if !d.generic.is_empty() || d.name.starts_with("_nexa_method_") {
                return Err("declare generic functions and methods at module scope".into());
            }
            let id = Id::symbol(&format!("component:{}:function", c.name), &d.name);
            sp.component_functions
                .insert(d.name.clone(), (id, signature(d, types)?));
            if d.asynchronous {
                sp.component_async.insert(id);
            }
        }
        for d in &mut c.functions {
            sp.declaration(d, &empty)?;
        }
        sp.names.clear();
        sp.asynchronous = false;
        for s in &mut c.states {
            sp.expr(&mut s.initial, &empty)?;
        }
        for e in c.computed.values_mut() {
            sp.expr(e, &empty)?;
        }
        if let Some(v) = &mut c.view {
            sp.node(v, &empty)?;
        }
    }
    sp.states = globals;
    sp.component_functions.clear();
    sp.component_async.clear();
    sp.computed.clear();
    // Expand queued bodies iteratively; new instantiations can extend the same worklist, bounded by the function format.
    while let Some((mut d, bindings)) = sp.queue.pop() {
        sp.declaration(&mut d, &bindings)?;
        concrete.push(d);
        if concrete.len() > limits::SPECIALIZATION_GUARD {
            return Err("specialized function limit".into());
        }
    }
    ast.functions = concrete;
    Ok(())
}

// Closed-world interface values use a private tagged record of optional concrete
// values. The VM needs no unchecked dynamic dispatch: each generated dispatcher
// uses ordinary typed calls, verified like any other function.
/// Recognizes the private tagged-record representation of interface type `t` (`&Type`).
///
/// Returns `Option<Vec<Type>>` with concrete payload types in tag order; returns `None` if the
/// record layout does not match the representation.
fn interface_variants(t: &Type) -> Option<Vec<Type>> {
    let Type::Struct(_, fields) = t else {
        return None;
    };
    if fields.first() != Some(&("_nexa_iface_tag".to_owned(), Type::Int)) {
        return None;
    }
    let mut variants = vec![];
    for (i, (name, t)) in fields.iter().skip(1).enumerate() {
        if name != &format!("_nexa_iface_{i}") {
            return None;
        }
        let Type::Optional(t) = t else { return None };
        variants.push((**t).clone());
    }
    Some(variants)
}

/// Lowers declared interfaces in `ast` (`&mut Ast`) into tagged types in `types` (`&mut
/// BTreeMap<String, Type>`) and generated dispatcher functions. `identity` (`Option<&str>`)
/// optionally qualifies nominal names.
///
/// Returns `Result<()>`; validates names, concrete implementations, method signatures and
/// variant/dispatcher limits. May insert types before a later error; generated dispatchers use
/// typed calls with a faulting default branch.
#[cfg(feature = "without-interfaces")]
fn prepare_interfaces(
    ast: &mut Ast,
    types: &mut BTreeMap<String, Type>,
    identity: Option<&str>,
    config: &crate::export_config::ContractConfig,
) -> Result<()> {
    if ast.interfaces.is_empty() {
        Ok(())
    } else {
        Err("feature disabled by compiler profile: interfaces".into())
    }
}
#[cfg(not(feature = "without-interfaces"))]
fn prepare_interfaces(
    ast: &mut Ast,
    types: &mut BTreeMap<String, Type>,
    identity: Option<&str>,
    config: &crate::export_config::ContractConfig,
) -> Result<()> {
    if ast.interfaces.is_empty() {
        return Ok(());
    }
    let mut concrete = vec![];
    for t in types.values() {
        if !type_exports::is_template(t) && interface_variants(t).is_none() && !concrete.contains(t)
        {
            concrete.push(t.clone());
        }
    }
    let mut generated = vec![];
    for (name, methods) in &ast.interfaces {
        if types.contains_key(name)
            || ["any", "numeric", "comparable"].contains(&name.as_str())
            || ast.states.iter().any(|s| &s.name == name)
            || ast.constants.iter().any(|(n, _, _)| n == name)
            || ast.components.iter().any(|c| &c.name == name)
        {
            return Err("duplicate or reserved interface name".into());
        }
        let methods = methods
            .iter()
            .map(|(n, args, result)| {
                Ok((
                    n.clone(),
                    args.iter()
                        .map(|t| resolve_type(t, types, &mut vec![]))
                        .collect::<Result<Vec<_>>>()?,
                    result
                        .as_ref()
                        .map(|t| resolve_type(t, types, &mut vec![]))
                        .transpose()?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let selected = config
            .interface_variants
            .get(name)
            .map(|names| {
                let mut selected = Vec::new();
                for name in names {
                    let t = types
                        .get(name)
                        .filter(|t| concrete.contains(t))
                        .ok_or_else(|| format!("unknown concrete interface variant {name}"))?;
                    if selected.contains(t) {
                        return Err("duplicate concrete interface variant".into());
                    }
                    selected.push(t.clone());
                }
                Ok::<_, String>(selected)
            })
            .transpose()?;
        let mut variants = vec![];
        for t in selected.as_ref().unwrap_or(&concrete) {
            let Type::Struct(ty, _) = t else { continue };
            let mut implements = true;
            for (method, args, result) in &methods {
                let wanted = method_name(ty, method);
                let Some(d) = ast
                    .functions
                    .iter()
                    .find(|f| f.name == wanted && !f.asynchronous)
                else {
                    implements = false;
                    break;
                };
                let sig = signature(d, types)?;
                let expected = Signature {
                    args: std::iter::once(t.clone())
                        .chain(args.iter().cloned())
                        .collect(),
                    result: result.clone(),
                };
                if sig != expected {
                    implements = false;
                    break;
                }
            }
            if implements {
                variants.push(t.clone());
            } else if selected.is_some() {
                return Err(format!(
                    "selected variant {ty} does not implement interface {name}"
                ));
            }
        }
        if methods.is_empty() {
            variants.extend([
                Type::Int,
                Type::Byte,
                Type::Float64,
                Type::Bool,
                Type::String,
                Type::Error,
            ]);
        }
        let mut fields = vec![("_nexa_iface_tag".into(), Type::Int)];
        for (i, t) in variants.iter().enumerate() {
            fields.push((
                format!("_nexa_iface_{i}"),
                Type::Optional(Arc::new(t.clone())),
            ));
        }
        let canonical = identity
            .map(|p| {
                if let Some(binding) = config.types.get(name) {
                    type_exports::versioned_nominal(p, &binding.name, binding.version)
                } else {
                    type_exports::nominal(p, name)
                }
            })
            .unwrap_or_else(|| name.clone());
        let interface = Type::Struct(canonical.clone(), fields.into());
        interface.validate()?;
        types.insert(name.clone(), interface.clone());
        for (method, args, result) in methods {
            let receiver = "_nexa_receiver".to_owned();
            let mut params = vec![(receiver.clone(), interface.clone())];
            params.extend(
                args.iter()
                    .enumerate()
                    .map(|(i, t)| (format!("_nexa_arg_{i}"), t.clone())),
            );
            let mut cases = vec![];
            for (i, t) in variants.iter().enumerate() {
                let Type::Struct(ty, _) = t else {
                    return Err("non-struct interface method receiver".into());
                };
                let value = Expr::Call(
                    None,
                    "unwrap".into(),
                    vec![Expr::Field(
                        Box::new(Expr::Name(receiver.clone())),
                        format!("_nexa_iface_{i}"),
                    )],
                );
                let call_args = std::iter::once(value)
                    .chain(params.iter().skip(1).map(|(n, _)| Expr::Name(n.clone())))
                    .collect();
                let call = Expr::Call(None, method_name(ty, &method), call_args);
                let body = if result.is_some() {
                    vec![Stmt::Return(Some(call)).into()]
                } else {
                    vec![Stmt::Eval(call).into(), Stmt::Return(None).into()]
                };
                cases.push((vec![Expr::Val(Value::Int(i as i64))], body));
            }
            // A malformed tag can only fault. It must not choose an arbitrary target.
            let invalid = Expr::Call(
                None,
                "unwrap".into(),
                vec![Expr::None(result.clone().unwrap_or(Type::Int))],
            );
            let default = if result.is_some() {
                vec![Stmt::Return(Some(invalid)).into()]
            } else {
                vec![Stmt::Eval(invalid).into(), Stmt::Return(None).into()]
            };
            let body = vec![Stmt::Switch(
                Expr::Field(Box::new(Expr::Name(receiver)), "_nexa_iface_tag".into()),
                cases,
                default,
            )
            .into()];
            generated.push(Decl {
                at: At::default(),
                name: method_name(&canonical, &method),
                method: None,
                generic: vec![],
                exported: ast.public_types.contains(name),
                asynchronous: false,
                params,
                result,
                body,
            });
        }
    }
    ast.functions.extend(generated);
    Ok(())
}

/** Adds what the sources, and the components of linked libraries, declare about the
host to `registry`, which already holds anything registered through the API. **/
fn declare_host(
    ast: &Ast,
    types: &BTreeMap<String, Type>,
    libs: &BTreeMap<String, Module>,
    registry: &mut contracts::Registry,
) -> Result<()> {
    let resolve = |ty: &mut Type| -> Result<()> {
        *ty = resolve_type(ty, types, &mut vec![])?;
        Ok(())
    };
    for f in &ast.host_functions {
        let mut f = f.clone();
        let signature = &mut f.signature;
        for ty in signature.args.iter_mut().chain(signature.result.iter_mut()) {
            resolve(ty)?;
        }
        let path = format!("{}::{}", f.alias, f.name);
        registry
            .merge_function(f)
            .map_err(|e| format!("host function {path}: {e}"))?;
    }
    for e in &ast.host_events {
        let mut e = e.clone();
        for ty in &mut e.args {
            resolve(ty)?;
        }
        let path = format!("{}::{}", e.alias, e.name);
        registry
            .merge_host_event(e)
            .map_err(|e| format!("host event {path}: {e}"))?;
    }
    for c in &ast.host_components {
        let mut c = c.clone();
        for p in &mut c.properties {
            resolve(&mut p.ty)?;
        }
        for event in &mut c.events {
            for ty in &mut event.args {
                resolve(ty)?;
            }
        }
        let name = c.name.clone();
        registry
            .merge_component(c)
            .map_err(|e| format!("host component {name}: {e}"))?;
    }
    for component in libs
        .values()
        .filter_map(|l| l.ui.as_ref())
        .flat_map(|v| &v.host)
    {
        registry
            .merge_component(component.clone())
            .map_err(|e| format!("host component {}: {e}", component.name))?;
    }
    Ok(())
}

/** The declarations of every host component that a template of `view` creates. **/
fn host_components_in_use(
    view: &ui::View,
    registry: &contracts::Registry,
) -> Vec<contracts::Component> {
    let used: BTreeSet<_> = std::iter::once(view.nodes.as_slice())
        .chain(view.components.iter().map(|c| c.nodes.as_slice()))
        .flatten()
        .filter(|n| matches!(n.kind, ui::NodeKind::Host))
        .map(|n| n.component)
        .collect();
    used.into_iter()
        .filter_map(|id| registry.component(id).cloned())
        .collect()
}

#[cfg(test)]
mod iterative_syntax_tests {
    use super::{lex, Expr, Parser, Stmt, Tok};

    #[test]
    fn expression_nesting_exceeds_previous_64_level_limit() {
        let source = format!("{}42{}", "(".repeat(256), ")".repeat(256));
        let mut parser = Parser {
            t: lex(&source).unwrap(),
            p: 0,
            instance_handlers: vec![],
            instance_handler_prefix: 0,
            disabled_features: vec![],
            source: 0,
            lines: vec![],
        };
        assert!(matches!(parser.expr(0).unwrap(), Expr::Val(_)));
        assert_eq!(parser.peek(), &Tok::End);

        let source = format!("{}true", "!".repeat(256));
        let mut parser = Parser {
            t: lex(&source).unwrap(),
            p: 0,
            instance_handlers: vec![],
            instance_handler_prefix: 0,
            disabled_features: vec![],
            source: 0,
            lines: vec![],
        };
        assert!(parser.expr(0).is_ok());
        assert_eq!(parser.peek(), &Tok::End);
    }

    #[test]
    fn statement_nesting_exceeds_previous_64_level_limit() {
        let source = format!(
            "{{ {} return 42; {} }}",
            "if true {".repeat(256),
            "}".repeat(256)
        );
        let mut parser = Parser {
            t: lex(&source).unwrap(),
            p: 0,
            instance_handlers: vec![],
            instance_handler_prefix: 0,
            disabled_features: vec![],
            source: 0,
            lines: vec![],
        };
        let body = parser.block().unwrap();
        assert!(matches!(body.first().map(|s| &s.what), Some(Stmt::If(..))));
        assert_eq!(parser.peek(), &Tok::End);
    }

    #[test]
    fn nested_switch_range_and_else_keep_statement_order() {
        let source = "{ switch 1 { case 1: for int i = range int[]{1} { if true { return 42; } else { return 0; } } default: return 0; } }";
        let mut parser = Parser {
            t: lex(source).unwrap(),
            p: 0,
            instance_handlers: vec![],
            instance_handler_prefix: 0,
            disabled_features: vec![],
            source: 0,
            lines: vec![],
        };
        let body = parser.block().unwrap();
        assert!(matches!(
            body.first().map(|s| &s.what),
            Some(Stmt::Switch(..))
        ));
        assert_eq!(parser.peek(), &Tok::End);
    }
}

#[cfg(test)]
mod iterative_literal_tests {
    use super::{literal, Expr, Value};
    use std::collections::BTreeMap;

    #[test]
    fn nested_constant_expression_does_not_recurse() {
        let mut expression = Expr::Val(Value::Int(1));
        for _ in 0..512 {
            expression = Expr::Unary("-", Box::new(expression));
        }
        assert_eq!(
            literal(&expression, &BTreeMap::new(), &BTreeMap::new(), &[]).unwrap(),
            Value::Int(1)
        );
    }

    #[test]
    fn short_circuit_does_not_evaluate_rhs() {
        let division = Expr::Binary(
            "/",
            Box::new(Expr::Val(Value::Int(1))),
            Box::new(Expr::Val(Value::Int(0))),
        );
        let short_circuit = |right: Expr| {
            let expression = Expr::Binary(
                "&&",
                Box::new(Expr::Val(Value::Bool(false))),
                Box::new(right),
            );
            literal(&expression, &BTreeMap::new(), &BTreeMap::new(), &[])
        };
        let comparison = Expr::Binary(
            "==",
            Box::new(division.clone()),
            Box::new(Expr::Val(Value::Int(0))),
        );
        assert_eq!(short_circuit(comparison).unwrap(), Value::Bool(false));
        // The skipped operand is not evaluated, but it must still be a bool.
        assert!(short_circuit(division).is_err());
    }
}

#[cfg(all(
    test,
    any(
        feature = "without-assembly",
        feature = "without-resources",
        feature = "without-viewnml",
        feature = "without-viewnxdart",
        feature = "without-loop-for",
        feature = "without-loop-conditional",
        feature = "without-loop-unlimited",
        feature = "without-loop-range",
        feature = "without-nsi"
    )
))]
mod hard_compilation_tests {
    use super::*;

    #[test]
    fn excluded_frontends_are_disabled_in_every_source_profile() {
        let registry = contracts::Registry::default();
        let module = compile_named_for_language(
            &["fn Main() {}\n"],
            false,
            None,
            &[],
            &registry,
            Language::PlusPlus,
        )
        .unwrap();
        assert_eq!(
            module.execution.disabled_features,
            compiler_profile(&[]).unwrap()
        );
        if cfg!(feature = "without-assembly") {
            assert!(module
                .execution
                .disabled_features
                .iter()
                .any(|name| name == "assembly"));
            assert!(assembly::compile(&[], false, None, &[], &registry, None)
                .unwrap_err()
                .contains("feature disabled by compiler profile: assembly"));
            let source = "fn Main() {\n\t#opcodel Return\n}\n";
            assert!(compile_named_for_language(
                &[source],
                false,
                None,
                &[],
                &registry,
                Language::PlusPlus
            )
            .unwrap_err()
            .contains("feature disabled by compiler profile: assembly"));
        }
        for (excluded, name, source) in [
            (
                cfg!(feature = "without-viewnml"),
                "viewnml",
                "component Main() {\n\tviewnml {\n\t\t<Text text=\"Nexa\" />\n\t}\n}\n",
            ),
            (
                cfg!(feature = "without-viewnxdart"),
                "viewnxdart",
                "component Main() {\n\tviewnxdart {\n\t\tText(text: \"Nexa\");\n\t}\n}\n",
            ),
        ] {
            if excluded {
                assert!(module
                    .execution
                    .disabled_features
                    .iter()
                    .any(|entry| entry == name));
                assert!(compile_named_for_language(
                    &[source],
                    false,
                    None,
                    &[],
                    &registry,
                    Language::Sharp
                )
                .unwrap_err()
                .contains(&format!("feature disabled by compiler profile: {name}")));
            }
        }
        for (excluded, name, header) in [
            (
                cfg!(feature = "without-loop-for"),
                "loop.for",
                "for int i = 0; i < 1; i++",
            ),
            (
                cfg!(feature = "without-loop-conditional"),
                "loop.conditional",
                "for false",
            ),
            (
                cfg!(feature = "without-loop-unlimited"),
                "loop.unlimited",
                "for",
            ),
            (
                cfg!(feature = "without-loop-range"),
                "loop.range",
                "for int i = range int[]{}",
            ),
        ] {
            if excluded {
                assert!(module
                    .execution
                    .disabled_features
                    .iter()
                    .any(|entry| entry == name));
                let source = format!("fn Main() {{\n\t{header} {{\n\t}}\n}}\n");
                assert!(compile_named_for_language(
                    &[&source],
                    false,
                    None,
                    &[],
                    &registry,
                    Language::PlusPlus
                )
                .unwrap_err()
                .contains(&format!("feature disabled by compiler profile: {name}")));
            }
        }
        if cfg!(feature = "without-resources") {
            assert!(module
                .execution
                .disabled_features
                .iter()
                .any(|name| name == "resources"));
            let source = "#embedl string Data = \"unused.txt\"\nfn Main() {}\n";
            assert!(compile_named_for_language(
                &[source],
                false,
                None,
                &[],
                &registry,
                Language::PlusPlus
            )
            .unwrap_err()
            .contains("feature disabled by compiler profile: resources"));
        }
    }
}

#[cfg(test)]
mod hard_compilation_capability_tests {
    use super::*;

    #[test]
    fn excluded_capabilities_reach_the_compiler_profile() {
        let disabled = compiler_profile(&[]).unwrap();
        for &name in features::BUILD_DISABLED_CAPABILITIES {
            assert!(disabled.iter().any(|entry| entry == name));
        }
        let registry = contracts::Registry::default();
        let module = compile_named_for_language(
            &["fn Main() {}\n"],
            false,
            None,
            &[],
            &registry,
            Language::PlusPlus,
        )
        .unwrap();
        assert_eq!(module.execution.disabled_features, disabled);
    }

    #[test]
    fn individually_excluded_capability_rejects_source() {
        let disabled = compiler_profile(&[]).unwrap();
        if disabled.len() != 1 {
            return;
        }
        let feature = disabled[0].as_str();
        let cases = [
            ("int", "int"),
            ("byte", "byte"),
            ("float64", "float64"),
            ("float8", "float8"),
            ("float16", "float16"),
            ("float32", "float32"),
            ("float128", "float128"),
            ("float256", "float256"),
            ("float512", "float512"),
            ("bool", "bool"),
            ("string", "string"),
            ("error", "error"),
            ("array", "int[2]"),
            ("slice", "int[]"),
            ("map", "map[string, int]"),
            ("tuple", "(int, string)"),
            ("optional", "?int"),
            ("reference", "HostSubscription"),
        ];
        if let Some((_, ty)) = cases.iter().find(|(name, _)| *name == feature) {
            let source = format!("fn Main() {{}}\nfn Accept({ty} value) {{}}\n");
            let error = compile_named_for_language(
                &[&source],
                false,
                None,
                &[],
                &contracts::Registry::default(),
                Language::PlusPlus,
            )
            .unwrap_err();
            assert!(
                error.contains(&format!("feature disabled by compiler profile: {feature}")),
                "{error}"
            );
        }
    }
}
