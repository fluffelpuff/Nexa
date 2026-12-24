//! Compile-time definitions and conditional selection for NX source files.
//! No textual macro expansion, host execution or changes to the runtime.
use super::*;
#[cfg(not(feature = "without-resources"))]
use std::path::Path;

fn expression(text: &str, definitions: &BTreeMap<String, Value>) -> Result<Value> {
    let mut tokens = lex(text)?;
    let mut i = 0;
    while i < tokens.len() {
        if matches!(&tokens[i], Tok::Word(w) if w == "defined") {
            let (Some(Tok::Sym("(")), Some(Tok::Word(name)), Some(Tok::Sym(")"))) =
                (tokens.get(i + 1), tokens.get(i + 2), tokens.get(i + 3))
            else {
                return Err("defined requires a definition name in parentheses".into());
            };
            let value = definitions.contains_key(name);
            tokens.splice(
                i..i + 4,
                [Tok::Word(if value { "true" } else { "false" }.into())],
            );
        }
        i += 1;
    }
    let mut p = Parser {
        t: tokens,
        p: 0,
        instance_handlers: vec![],
        instance_handler_prefix: 0,
        disabled_features: vec![],
        source: 0,
        lines: vec![],
    };
    let expr = p.expr(0)?;
    if p.peek() != &Tok::End {
        return Err("trailing compile-time expression".into());
    }
    // Preprocessor scalars never reach the binary, so the runtime type profile
    // (without-bool, without-int, ...) must not restrict #if and #define.
    let value = literal(&expr, &BTreeMap::new(), definitions, &[])?;
    if !matches!(
        value,
        Value::Bool(_)
            | Value::Int(_)
            | Value::Byte(_)
            | Value::Float64(_)
            | Value::Float(..)
            | Value::String(_)
    ) {
        return Err("compiler definition must be scalar".into());
    }
    Ok(value)
}
fn condition(text: &str, definitions: &BTreeMap<String, Value>) -> Result<bool> {
    match expression(text, definitions)? {
        Value::Bool(b) => Ok(b),
        _ => Err("compile-time condition must be bool".into()),
    }
}
fn definition_name(name: &str) -> Result<&str> {
    if valid_name(name) && !matches!(name, "true" | "false" | "defined") {
        Ok(name)
    } else {
        Err("invalid compiler definition name".into())
    }
}
fn split(text: &str) -> (&str, &str) {
    let text = text.trim();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    (&text[..end], text[end..].trim())
}
fn define(definitions: &mut BTreeMap<String, Value>, name: &str, value: &str) -> Result<()> {
    let name = definition_name(name)?;
    let value = if value.is_empty() {
        Value::Bool(true)
    } else {
        expression(value, definitions)?
    };
    if definitions.contains_key(name) {
        return Err(format!("compiler definition already exists: {name}"));
    }
    definitions.insert(name.into(), value);
    Ok(())
}
pub(super) fn initial(values: &[String]) -> Result<BTreeMap<String, Value>> {
    let mut definitions = BTreeMap::new();
    for value in values {
        let (name, value) = value.split_once('=').unwrap_or((value.as_str(), ""));
        define(&mut definitions, name, value)?;
    }
    Ok(definitions)
}

#[derive(Clone, Copy)]
enum Warning {
    Normal,
    Error,
    Ignore,
}
enum Kind {
    If,
    Switch(Option<Value>),
    /// `#jit` or `#aot`; an active `#jit` keeps the line of its directive.
    Hint(Option<u32>),
}
struct Frame {
    kind: Kind,
    parent: bool,
    active: bool,
    matched: bool,
    otherwise: bool,
}
fn active(stack: &[Frame]) -> bool {
    stack.last().is_none_or(|f| f.active)
}
fn no_arg(rest: &str) -> Result<()> {
    if rest.is_empty() {
        Ok(())
    } else {
        Err("unexpected directive operand".into())
    }
}

/// Removes comments from a line for directive recognition, retaining quoted data.
/// The original source is passed to the language lexer unchanged.
pub(crate) fn code_line(line: &str, comment: &mut bool, quoted: &mut bool) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < line.len() {
        let tail = &line[i..];
        if *comment {
            if tail.starts_with("**/") {
                *comment = false;
                i += 3;
                out.push(' ');
            } else {
                i += tail.chars().next().unwrap().len_utf8();
            }
            continue;
        }
        if !*quoted && tail.starts_with("/**") {
            *comment = true;
            i += 3;
            out.push(' ');
            continue;
        }
        let c = tail.chars().next().unwrap();
        i += c.len_utf8();
        out.push(c);
        if *quoted && c == '\\' {
            if let Some(c) = line[i..].chars().next() {
                i += c.len_utf8();
                out.push(c);
            }
        } else if c == '"' {
            *quoted = !*quoted;
        }
    }
    out
}
#[cfg(not(feature = "without-resources"))]
fn quote(text: &str) -> String {
    let mut result = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => result.push_str("\\\\"),
            '"' => result.push_str("\\\""),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c => result.push(c),
        }
    }
    result.push('"');
    result
}
fn message(text: &str, definitions: &BTreeMap<String, Value>) -> Result<String> {
    match expression(text, definitions)? {
        Value::String(s) => Ok(s.to_string()),
        _ => Err("directive message must be a string".into()),
    }
}
#[cfg(not(feature = "without-resources"))]
fn embed(
    text: &str,
    directory: Option<&Path>,
    resources: &mut BTreeMap<String, Vec<u8>>,
    embedded: &mut Vec<nexa::execution::EmbeddedResource>,
    expose: bool,
) -> Result<String> {
    let directory = directory.ok_or("resource embedding requires a source-file directory")?;
    let mut p = Parser {
        t: lex(text)?,
        p: 0,
        instance_handlers: vec![],
        instance_handler_prefix: 0,
        disabled_features: vec![],
        source: 0,
        lines: vec![],
    };
    let ty = p.ty()?;
    let name = p.name()?;
    p.expect("=")?;
    let Tok::Str(path) = p.next() else {
        return Err("expected resource file path".into());
    };
    if p.peek() != &Tok::End {
        return Err("trailing resource declaration".into());
    }
    let type_text = if ty == Type::String {
        "string"
    } else if ty == Type::Slice(Arc::new(Type::Byte)) {
        "byte[]"
    } else {
        return Err("resource type must be string or byte[]".into());
    };
    let path = directory.join(path);
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    embedded.push(nexa::execution::EmbeddedResource {
        name: name.clone(),
        data: bytes.clone(),
        text: ty == Type::String,
    });
    if expose {
        resources.insert(name.clone(), bytes.clone());
    }
    let value = if ty == Type::String {
        quote(&String::from_utf8(bytes).map_err(|_| "string resource is not UTF-8")?)
    } else {
        format!(
            "byte[]{{{}}}",
            bytes
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    Ok(format!("const {type_text} {name} = {value};"))
}

#[cfg(feature = "without-resources")]
fn embed(
    _text: &str,
    _directory: Option<&Path>,
    _resources: &mut BTreeMap<String, Vec<u8>>,
    _embedded: &mut Vec<nexa::execution::EmbeddedResource>,
    _expose: bool,
) -> Result<String> {
    Err("feature disabled by compiler profile: resources".into())
}

/// Conditional directives are evaluated before parsing. Registry and opcode
/// block entries are passed on as explicit per-line directive tokens.
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    source: &str,
    definitions: &mut BTreeMap<String, Value>,
    directory: Option<&Path>,
    disabled: &[String],
    source_features: &mut u8,
    resources: &mut BTreeMap<String, Vec<u8>>,
    embedded: &mut Vec<nexa::execution::EmbeddedResource>,
    mut foreign: Option<&mut Vec<foreign::Block>>,
    wasm_target: bool,
    build: nexa::foreign::BuildFeatures,
    jit_blocks: &mut Vec<(u32, u32)>,
) -> Result<String> {
    let expose = features::require_compiler_feature(disabled, "fs").is_ok();
    let mut stack = Vec::<Frame>::new();
    let mut declaration = String::new();
    let mut block: Option<(&str, bool)> = None;
    let mut warning = Warning::Normal;
    let mut warnings = Vec::new();
    let (mut comment, mut quoted) = (false, false);
    // The open comment began on a directive line, which is not passed on.
    let mut directive_comment = false;
    let mut output = String::new();
    let mut nml: Option<formatter::MarkupLayout> = None;
    // Foreign text bypasses the Nexa comment/string scanner. Inactive
    // conditional branches are skipped without reading external files.
    let mut foreign_block: Option<(usize, bool, String, String, Vec<String>)> = None;
    let hints = formatter::hint_blocks(source);
    for (number, line) in source.lines().enumerate() {
        if let Some((depth, enabled, kind, header, lines)) = foreign_block.as_mut() {
            if line
                .strip_prefix("\t".repeat(*depth).as_str())
                .is_some_and(|text| text == "#end")
            {
                if *enabled {
                    let block = foreign::parse(kind, header, lines, directory, disabled)
                        .map_err(|error| format!("line {}: {error}", number + 1))?;
                    foreign
                        .as_deref_mut()
                        .ok_or("foreign binding output required")?
                        .push(block);
                }
                foreign_block = None;
            } else if *enabled {
                let prefix = "\t".repeat(*depth + 1);
                let content = if let Some(content) = line.strip_prefix(prefix.as_str()) {
                    content
                } else if line.trim().is_empty() {
                    ""
                } else {
                    return Err("invalid foreign source indentation".into());
                };
                lines.push(content.to_owned());
            }
            output.push('\n');
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        // Use the formatter's markup modes so embedded text and bindings
        // cannot be mistaken for compiler directives or the view terminator.
        if let Some(markup) = nml.as_mut() {
            if active(&stack) {
                output.push_str(line);
            }
            output.push('\n');
            let brace = markup
                .closing_brace(line.trim())
                .map_err(|e| format!("line {}: {e}", number + 1))?;
            if let Some(brace) = brace {
                nml = None;
                code_line(&line.trim()[brace..], &mut comment, &mut quoted);
            }
            continue;
        }
        let in_quote = quoted;
        directive_comment &= comment;
        let uncommented = code_line(line, &mut comment, &mut quoted);
        let code = uncommented.trim();
        let directive = if in_quote {
            None
        } else {
            code.strip_prefix('#')
        };
        directive_comment |= comment && directive.is_some();
        let result = (|| -> Result<()> {
            if let Some((kind, enabled)) = block {
                if let Some(rest) = directive {
                    let (name, rest) = split(rest);
                    if name != "end" {
                        return Err(format!("unexpected #{name} in #{kind}"));
                    }
                    no_arg(rest)?;
                    if !declaration.is_empty() {
                        return Err("unterminated declaration in #registry".into());
                    }
                    block = None;
                } else if enabled && !code.is_empty() {
                    if kind == "embed" {
                        output.push_str(&embed(code, directory, resources, embedded, expose)?);
                    } else if kind == "dynlib" {
                        output.push_str(&format!("#dynlibl {code}"));
                    } else if kind == "registry" {
                        // A component declaration spans lines up to its closing brace.
                        if !declaration.is_empty() {
                            declaration.push(' ');
                        }
                        declaration.push_str(code);
                        let open = declaration.matches('{').count();
                        let closed = declaration.matches('}').count();
                        if closed > open {
                            return Err("unmatched brace in #registry".into());
                        }
                        if open == closed {
                            output.push_str(&format!("#registryl {declaration}"));
                            declaration.clear();
                        }
                    } else {
                        output.push_str(&format!("#{kind}l {code}"));
                    }
                }
                return Ok(());
            }
            let Some(directive) = directive else {
                if active(&stack) {
                    output.push_str(if directive_comment {
                        &uncommented
                    } else {
                        line
                    });
                }
                if formatter::opens_view(code) {
                    nml = Some(formatter::MarkupLayout::new(indent));
                }
                return Ok(());
            };
            let (name, rest) = split(directive);
            match name {
                "if" | "ifdef" | "ifndef" => {
                    let parent = active(&stack);
                    let matched = if !parent {
                        false
                    } else if name == "if" {
                        condition(rest, definitions)?
                    } else {
                        definitions.contains_key(definition_name(rest)?) == (name == "ifdef")
                    };
                    stack.push(Frame {
                        kind: Kind::If,
                        parent,
                        active: parent && matched,
                        matched,
                        otherwise: false,
                    });
                }
                "elif" => {
                    let frame = stack.last_mut().ok_or("#elif without #if")?;
                    if !matches!(&frame.kind, Kind::If) || frame.otherwise {
                        return Err("misplaced #elif".into());
                    }
                    frame.active = frame.parent && !frame.matched && condition(rest, definitions)?;
                    frame.matched |= frame.active;
                }
                "else" | "default" => {
                    no_arg(rest)?;
                    let frame = stack.last_mut().ok_or("unmatched directive alternative")?;
                    if frame.otherwise
                        || matches!(&frame.kind, Kind::Hint(_))
                        || (name == "else") != matches!(&frame.kind, Kind::If)
                    {
                        return Err("misplaced directive alternative".into());
                    }
                    frame.otherwise = true;
                    frame.active = frame.parent && !frame.matched;
                    frame.matched |= frame.active;
                }
                "switch" => {
                    let parent = active(&stack);
                    let value = if parent {
                        Some(expression(rest, definitions)?)
                    } else {
                        None
                    };
                    stack.push(Frame {
                        kind: Kind::Switch(value),
                        parent,
                        active: false,
                        matched: false,
                        otherwise: false,
                    });
                }
                "case" => {
                    let frame = stack.last_mut().ok_or("#case without #switch")?;
                    let Kind::Switch(value) = &frame.kind else {
                        return Err("#case without #switch".into());
                    };
                    if frame.otherwise {
                        return Err("#case after #default".into());
                    }
                    frame.active = if let Some(value) = value {
                        !frame.matched && *value == expression(rest, definitions)?
                    } else {
                        false
                    };
                    frame.matched |= frame.active;
                }
                "end" => {
                    no_arg(rest)?;
                    let frame = stack.pop().ok_or("unmatched #end")?;
                    if let Kind::Hint(Some(start)) = frame.kind {
                        jit_blocks.push((start, number as u32 + 1));
                    }
                }
                "registry" | "dynlib" | "opcode" | "embed" => {
                    no_arg(rest)?;
                    if active(&stack) {
                        if name == "opcode" {
                            features::require_compiler_feature(disabled, "assembly")?;
                            *source_features |= features::SOURCE_ASSEMBLY;
                        }
                        if name == "embed" {
                            features::require_compiler_feature(disabled, "resources")?;
                            *source_features |= features::SOURCE_RESOURCES;
                        }
                    }
                    let kind = match name {
                        "registry" => "registry",
                        "dynlib" => "dynlib",
                        "opcode" => "opcode",
                        _ => "embed",
                    };
                    block = Some((kind, active(&stack)));
                }
                "scriptrun" | "vmrun" => {
                    let enabled = active(&stack);
                    if enabled && !cfg!(feature = "vmscript") {
                        return Err(format!("#{name}: {}", nexa::foreign::VMSCRIPT_UNAVAILABLE));
                    }
                    if enabled && (wasm_target || cfg!(target_arch = "wasm32")) {
                        return Err(format!(
                            "#{name} is not supported for the WebAssembly target"
                        ));
                    }
                    if enabled {
                        build.require(foreign::directive_language(name, split(rest).0)?)?;
                    }
                    if enabled && foreign.is_none() {
                        return Err(
                            "foreign-language source requires the binding-aware compiler API"
                                .into(),
                        );
                    }
                    foreign_block = Some((
                        indent,
                        enabled,
                        name.to_owned(),
                        rest.to_owned(),
                        Vec::new(),
                    ));
                }
                _ if !active(&stack) && !hints.contains(&number) => {}
                // An active `#jit` block marks the functions declared in it; the
                // compiler receives its lines. `#aot` has no backend yet: its
                // content compiles as if the hint were absent.
                "jit" | "aot" => {
                    // Only what stands between `#jit` and `#end` is translated.
                    if name == "jit" && active(&stack) && !hints.contains(&number) {
                        return Err("#jit needs a matching #end".into());
                    }
                    if hints.contains(&number) {
                        let parent = active(&stack);
                        let start = (name == "jit" && parent).then_some(number as u32 + 1);
                        stack.push(Frame {
                            kind: Kind::Hint(start),
                            parent,
                            active: parent,
                            matched: true,
                            otherwise: false,
                        });
                    }
                }
                "define" => {
                    let (name, value) = split(rest);
                    define(definitions, name, value)?;
                }
                "undef" => {
                    definitions.remove(definition_name(rest)?);
                }
                "assert" => {
                    if !condition(rest, definitions)? {
                        return Err(format!("compile-time assertion failed: {rest}"));
                    }
                }
                "error" => return Err(message(rest, definitions)?),
                "message" => eprintln!("Nexa: {}", message(rest, definitions)?),
                "warning" => {
                    let text = message(rest, definitions)?;
                    match warning {
                        Warning::Normal => eprintln!("Nexa warning: {text}"),
                        Warning::Error => return Err(text),
                        Warning::Ignore => {}
                    }
                }
                "diagnostic" => match rest {
                    "push" => warnings.push(warning),
                    "pop" => warning = warnings.pop().ok_or("#diagnostic pop without push")?,
                    "warning" => warning = Warning::Normal,
                    "error" => warning = Warning::Error,
                    "ignore" => warning = Warning::Ignore,
                    _ => {
                        return Err(
                            "expected #diagnostic push, pop, warning, error or ignore".into()
                        )
                    }
                },
                "registryl" | "dynlibl" | "opcodel" => {
                    if name == "opcodel" {
                        features::require_compiler_feature(disabled, "assembly")?;
                        *source_features |= features::SOURCE_ASSEMBLY;
                    }
                    if rest.is_empty() {
                        return Err("missing directive operand".into());
                    }
                    output.push_str(&format!("#{name} {rest}"));
                }
                "embedl" => {
                    features::require_compiler_feature(disabled, "resources")?;
                    *source_features |= features::SOURCE_RESOURCES;
                    output.push_str(&embed(rest, directory, resources, embedded, expose)?);
                }
                "anlang" | "file" | "export" => {
                    return Err(format!(
                        "#{name} requires the deferred foreign-language integration"
                    ))
                }
                _ => return Err(format!("unknown compiler directive #{name}")),
            }
            Ok(())
        })();
        result.map_err(|e| format!("line {}: {e}", number + 1))?;
        output.push('\n');
    }
    if foreign_block.is_some() || block.is_some() || !stack.is_empty() {
        return Err("unterminated compiler directive block".into());
    }
    if comment {
        return Err("unterminated Nexa comment".into());
    }
    if !warnings.is_empty() {
        return Err("unbalanced #diagnostic push".into());
    }
    Ok(output)
}
