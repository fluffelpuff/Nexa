//! Canonical line layout for NX++ and NX#; shared by the compiler and formatter.
use crate::Result;
use std::collections::{BTreeSet, VecDeque};

#[derive(Default)]
struct Layout {
    // Real code delimiters. Comments, strings and NML are tracked separately.
    delimiters: Vec<char>,
    directives: Vec<String>,
    // The lines on which the open delimiters and directives began, for errors.
    delimiter_lines: Vec<usize>,
    directive_lines: Vec<usize>,
    // The line on which the open comment or string began.
    open_since: usize,
    // Open braces of a multiline host declaration.
    declaration: usize,
    comment: bool,
    quoted: bool,
    markup: Option<MarkupLayout>,
    // Multiline strings and comments retain their content bytes.
    continuation: bool,
    // A comment that began on a directive or host declaration line is open.
    directive_comment: bool,
    // The last code token was `viewnml`.
    after_viewnml: bool,
    // The line ends with the `{` of a view. Comments may separate it from `viewnml`.
    view_opened: bool,
}

/// Whether a line that starts in code ends inside a string, so that the white space
/// at its end is part of the program.
fn ends_in_string(line: &str) -> bool {
    let (mut comment, mut quoted) = (false, false);
    super::directives::code_line(line, &mut comment, &mut quoted);
    quoted
}

fn leading_closers(text: &str) -> usize {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .take_while(|c| matches!(*c, '}' | ')' | ']'))
        .count()
}
fn opening_directive(name: &str) -> bool {
    matches!(
        name,
        "if" | "ifdef"
            | "ifndef"
            | "switch"
            | "opcode"
            | "registry"
            | "dynlib"
            | "embed"
            | "anlang"
            | "scriptrun"
            | "vmrun"
    )
}
fn branch_directive(name: &str) -> bool {
    matches!(name, "else" | "elif" | "case" | "default")
}
fn hint_directive(name: &str) -> bool {
    matches!(name, "jit" | "aot")
}

fn open_view(layout: &mut Layout) {
    if std::mem::take(&mut layout.view_opened) {
        let base = (layout.delimiters.len() + layout.directives.len()).saturating_sub(1);
        layout.markup = Some(MarkupLayout::new(base));
    }
}

/// Whether code, with its comments removed, is the line that opens a view.
pub(super) fn opens_view(code: &str) -> bool {
    code.split_whitespace().eq(["viewnml", "{"])
}

/// Line numbers (from zero) of the `#jit`/`#aot` directives that open a block.
/// Both also work as a single line, so a block is recognised by its own `#end`:
/// the next unbalanced one, at the same indentation as the directive.
pub(crate) fn hint_blocks(source: &str) -> BTreeSet<usize> {
    let mut blocks = BTreeSet::new();
    if !source.contains("#jit") && !source.contains("#aot") {
        return blocks;
    }
    let mut directives: Vec<(usize, usize, String)> = Vec::new();
    let (mut comment, mut quoted) = (false, false);
    let mut markup: Option<MarkupLayout> = None;
    let mut foreign: Option<usize> = None;
    for (number, line) in source.lines().enumerate() {
        let indent = line.len() - line.trim_start().len();
        // Foreign source and markup text are not Nexa directives.
        if let Some(depth) = foreign {
            if line.strip_prefix("\t".repeat(depth).as_str()) != Some("#end") {
                continue;
            }
            foreign = None;
            directives.push((number, depth, "end".into()));
            continue;
        }
        if let Some(open) = markup.as_mut() {
            // Malformed markup is reported by the caller's own pass.
            if let Ok(Some(brace)) = open.closing_brace(line.trim()) {
                markup = None;
                super::directives::code_line(&line.trim()[brace..], &mut comment, &mut quoted);
            }
            continue;
        }
        let in_quote = quoted;
        let code = super::directives::code_line(line, &mut comment, &mut quoted);
        let code = code.trim();
        if opens_view(code) {
            markup = Some(MarkupLayout::new(indent));
        }
        let Some(rest) = code.strip_prefix('#').filter(|_| !in_quote) else {
            continue;
        };
        let name = rest.split_whitespace().next().unwrap_or("");
        if matches!(name, "scriptrun" | "vmrun") {
            foreign = Some(indent);
        }
        directives.push((number, indent, name.to_owned()));
    }
    // An `#end` that no other directive needs is required before any hint can
    // be a block. Inner hints are decided first so that they nest.
    let ends = directives.iter().filter(|d| d.2 == "end").count();
    let mut spare = ends.saturating_sub(
        directives
            .iter()
            .filter(|d| opening_directive(&d.2))
            .count(),
    );
    for i in (0..directives.len()).rev() {
        let (number, indent, ref name) = directives[i];
        if spare == 0 || !hint_directive(name) {
            continue;
        }
        let mut nested = 0usize;
        for &(line, end_indent, ref other) in &directives[i + 1..] {
            if opening_directive(other) || blocks.contains(&line) {
                nested += 1;
            } else if other.as_str() == "end" && nested > 0 {
                nested -= 1;
            } else if other.as_str() == "end" {
                if end_indent == indent {
                    blocks.insert(number);
                    spare -= 1;
                }
                break;
            } else if nested == 0 && branch_directive(other) {
                break;
            }
        }
    }
    blocks
}
fn raw_directive(name: &str) -> bool {
    matches!(
        name,
        "opcode" | "registry" | "dynlib" | "embed" | "anlang" | "scriptrun" | "vmrun"
    )
}

/// Tokens used solely for layout. Their spelling (including string escapes) is
/// preserved. The real lexer/parser remains responsible for language syntax.
fn pieces(text: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let tail = &text[i..];
        let c = tail.chars().next().unwrap();
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let start = i;
        if let Some(body) = tail.strip_prefix("/**") {
            i += body.find("**/").map_or(tail.len(), |n| n + 6);
        } else if c == '"' {
            i += 1;
            while i < text.len() {
                let c = text[i..].chars().next().unwrap();
                i += c.len_utf8();
                if c == '\\' {
                    if let Some(c) = text[i..].chars().next() {
                        i += c.len_utf8();
                    }
                } else if c == '"' {
                    break;
                }
            }
        } else if c.is_ascii_digit() {
            i += 1;
            // Preserve decimal, exponent and hexadecimal spelling.
            while i < text.len() {
                let b = text.as_bytes()[i];
                if b.is_ascii_alphanumeric()
                    || b == b'_'
                    || (b == b'.' && text.as_bytes().get(i + 1).is_some_and(u8::is_ascii_digit))
                    || (matches!(b, b'+' | b'-') && matches!(text.as_bytes()[i - 1], b'e' | b'E'))
                {
                    i += 1;
                } else {
                    break;
                }
            }
        } else if c.is_ascii_alphabetic() || c == '_' {
            i += 1;
            while text
                .as_bytes()
                .get(i)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                i += 1;
            }
        } else if let Some(op) = [
            "...", "::", ":=", "==", "!=", "<=", ">=", "&&", "||", "++", "--", "->",
        ]
        .iter()
        .find(|op| tail.starts_with(**op))
        {
            i += op.len();
        } else {
            i += c.len_utf8();
        }
        result.push(&text[start..i]);
    }
    result
}
/// Looks for `//` or `/*` outside strings and `/** ... **/` comments.
fn has_unsupported_comment(text: &str) -> bool {
    pieces(text).iter().any(|token| {
        let offset = token.as_ptr() as usize - text.as_ptr() as usize;
        starts_unsupported_comment(&text[offset..])
    })
}
fn binary(t: &str) -> bool {
    matches!(
        t,
        "=" | ":="
            | "+"
            | "-"
            | "*"
            | "/"
            | "%"
            | "=="
            | "!="
            | "<"
            | "<="
            | ">"
            | ">="
            | "&&"
            | "||"
            | "->"
    )
}
fn unary(tokens: &[&str], i: usize) -> bool {
    if matches!(tokens[i], "!" | "?") {
        return true;
    }
    if tokens[i] != "-" {
        return false;
    }
    i == 0
        || binary(tokens[i - 1])
        || matches!(
            tokens[i - 1],
            "(" | "[" | "{" | "," | ":" | ";" | "return" | "case" | "await"
        )
}
fn block_header(tokens: &[&str]) -> bool {
    tokens.iter().take(3).any(|t| {
        matches!(
            *t,
            "fn" | "struct"
                | "enum"
                | "interface"
                | "component"
                | "if"
                | "else"
                | "elseif"
                | "for"
                | "switch"
                | "viewnml"
                | "viewnxdart"
                | "timer"
                | "on"
                | "onevent"
        )
    })
}
fn space(tokens: &[&str], i: usize) -> bool {
    let a = tokens[i - 1];
    let b = tokens[i];
    if a.starts_with("/**") || b.starts_with("/**") {
        return true;
    }
    if i == 1 && a == "}" && b == "{" {
        return true;
    }
    // Two tokens must never grow into one: `- -x` is not `--x`, `! =` is not `!=`.
    let digit = |t: &str| t.starts_with(|c: char| c.is_ascii_digit());
    if pieces(&format!("{a}{b}")).first() != Some(&a)
        || (a == "." && b == ".")
        || (digit(a) && b == "." && tokens.get(i + 1).is_some_and(|t| digit(t)))
    {
        return true;
    }
    if a == ":" && b == "]" {
        return false;
    }
    if matches!(
        b,
        ")" | "]" | "," | ";" | ":" | "." | "::" | "++" | "--" | "..." | "@"
    ) || matches!(a, "(" | "[" | "." | "::" | "@")
    {
        return false;
    }
    if b == "}" {
        return false;
    }
    if a == "{" {
        return false;
    }
    if unary(tokens, i - 1) {
        return false;
    }
    if binary(a) || (binary(b) && !unary(tokens, i)) {
        return true;
    }
    if matches!(a, "," | ";" | ":") {
        return true;
    }
    if b == "(" {
        return matches!(a, "if" | "for" | "switch" | "return" | "case" | ")");
    }
    if b == "[" {
        return false;
    }
    if b == "{" {
        // Blocks have a separating space. Aggregate/record literals do not.
        let mut nested = 0usize;
        for token in &tokens[..i] {
            match *token {
                "(" | "[" | "{" => nested += 1,
                ")" | "]" | "}" => nested = nested.saturating_sub(1),
                _ => {}
            }
        }
        return nested == 0
            && block_header(tokens)
            && (i + 1 == tokens.len()
                || (tokens.get(i + 1) == Some(&"}")
                    && (i + 2 == tokens.len() || tokens.get(i + 2) == Some(&"else")))
                || (i + 2 == tokens.len() && tokens[i + 1].starts_with("/**")));
    }
    if b == "?" || b == "!" || unary(tokens, i) {
        return true;
    }
    if a == "}" && b == "else" {
        return true;
    }
    true
}
fn spacing(text: &str) -> String {
    let tokens = pieces(text);
    let mut out = String::new();
    for (i, t) in tokens.iter().enumerate() {
        if i > 0 && space(&tokens, i) {
            out.push(' ');
        }
        out.push_str(t);
    }
    out
}

// Split compact source blocks and statement lists before applying indentation.
// Tokens are slices of `text`, so splitting preserves literal and comment bytes.
// Aggregate literals, parenthesized expressions and the two for-header semicolons
// are not statement boundaries.
fn split_code_line(text: &str, brace_follows: bool) -> Option<Vec<&str>> {
    let tokens = pieces(text);
    let offset = |t: &str| t.as_ptr() as usize - text.as_ptr() as usize;
    let split_after = |i: usize| {
        let end = offset(tokens[i]) + tokens[i].len();
        Some(vec![text[..end].trim_end(), text[end..].trim_start()])
    };
    // NML owns the bytes between its braces. Do not tokenize or reformat its
    // inner markup as ordinary Nexa statements.
    let mut code = (0..tokens.len()).filter(|&i| !tokens[i].starts_with("/**"));
    let view = match (code.next(), code.next()) {
        (Some(a), Some(b)) if tokens[a] == "viewnml" && tokens[b] == "{" => Some(b),
        _ => None,
    };
    if let Some(brace) = view.filter(|&brace| tokens.len() > brace + 1) {
        let mut depth = 1usize;
        let mut closing = None;
        for &token in tokens.iter().skip(brace + 1) {
            if token == "{" {
                depth += 1;
            } else if token == "}" {
                depth -= 1;
                if depth == 0 {
                    closing = Some(offset(token));
                    break;
                }
            }
        }
        let end = closing?;
        let begin = offset(tokens[brace]) + 1;
        if end > begin && !text[begin..end].trim().is_empty() {
            let mut parts = vec![
                text[..begin].trim_end(),
                text[begin..end].trim(),
                &text[end..end + 1],
            ];
            if !text[end + 1..].trim().is_empty() {
                parts.push(text[end + 1..].trim());
            }
            return Some(parts);
        }
        return None;
    }
    let mut nested = Vec::new();
    let mut header_start = 0;
    for (i, &token) in tokens.iter().enumerate() {
        let next = tokens.get(i + 1).copied();
        let header = &tokens[header_start..i];
        match token {
            "(" | "[" => nested.push(token),
            ")" | "]" => {
                if !nested.is_empty() {
                    nested.pop();
                }
            }
            "{" => {
                if nested.is_empty() && block_header(header) {
                    // A collection in a condition/range may precede the real
                    // block. Its closing brace is followed by expression syntax.
                    let mut depth = 1usize;
                    let mut closing = None;
                    for (j, &t) in tokens.iter().enumerate().skip(i + 1) {
                        if t == "{" {
                            depth += 1;
                        } else if t == "}" {
                            depth -= 1;
                            if depth == 0 {
                                closing = Some(j);
                                break;
                            }
                        }
                    }
                    // With the block's `{` on the next line, a literal may end
                    // this one.
                    let aggregate = closing.is_some_and(|j| match tokens.get(j + 1) {
                        None => brace_follows,
                        Some(&t) => {
                            matches!(t, "{" | "." | "[" | ",")
                                || binary(t)
                                || (t == ";" && header.contains(&"for"))
                        }
                    });
                    if !aggregate {
                        if next == Some("}") {
                            if tokens
                                .get(i + 2)
                                .is_some_and(|t| *t != "else" && !t.starts_with("/**"))
                            {
                                return split_after(i + 1);
                            }
                            // Empty blocks stay compact; an else header may follow.
                            nested.push(token);
                            continue;
                        }
                        if next.is_some()
                            && !(i + 2 == tokens.len()
                                && next.is_some_and(|t| t.starts_with("/**")))
                        {
                            return split_after(i);
                        }
                    }
                }
                nested.push(token);
            }
            "}" => {
                if !nested.is_empty() {
                    nested.pop();
                } else if i == 0 {
                    if next == Some("else") {
                        header_start = 1;
                    } else if next.is_some_and(|t| {
                        // `} {` ends a header that holds a literal over several lines.
                        !matches!(t, ";" | "," | ")" | "]" | "{") && !t.starts_with("/**")
                    }) {
                        return split_after(i);
                    }
                }
            }
            ";" if nested.is_empty() && !header.contains(&"for") => {
                if next.is_some_and(|t| !t.starts_with("/**")) {
                    return split_after(i);
                }
            }
            ":" if nested.is_empty()
                && matches!(header.first().copied(), Some("case" | "default")) =>
            {
                if next.is_some_and(|t| !t.starts_with("/**")) {
                    return split_after(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// `//` and `/*` are not comments. Respacing them as operators would silently
/// rewrite the source, so formatting stops instead.
fn unsupported_comment(line_no: usize) -> String {
    format!("line {}: Nexa comments require /** ... **/", line_no + 1)
}
fn starts_unsupported_comment(tail: &str) -> bool {
    tail.starts_with("//") || (tail.starts_with("/*") && !tail.starts_with("/**"))
}

// Track delimiters without treating comments or quoted content as source.
fn code_delimiters(layout: &mut Layout, text: &str, line_no: usize) -> Result<()> {
    let mut i = 0;
    while i < text.len() {
        let tail = &text[i..];
        if layout.comment {
            if tail.starts_with("**/") {
                layout.comment = false;
                i += 3;
            } else {
                i += tail.chars().next().unwrap().len_utf8();
            }
            continue;
        }
        if !layout.quoted && tail.starts_with("/**") {
            layout.comment = true;
            layout.open_since = line_no;
            i += 3;
            continue;
        }
        if !layout.quoted && starts_unsupported_comment(tail) {
            return Err(unsupported_comment(line_no));
        }
        let c = tail.chars().next().unwrap();
        i += c.len_utf8();
        if layout.quoted {
            if c == '\\' {
                if let Some(c) = text[i..].chars().next() {
                    i += c.len_utf8();
                }
            } else if c == '"' {
                layout.quoted = false;
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i - c.len_utf8();
            i = text[start..]
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .map_or(text.len(), |n| start + n);
            layout.after_viewnml = &text[start..i] == "viewnml";
            layout.view_opened = false;
            continue;
        }
        if !c.is_whitespace() {
            // With more code behind the `{`, the line has been read as code.
            layout.view_opened = c == '{' && layout.after_viewnml;
            layout.after_viewnml = false;
        }
        match c {
            '"' => {
                layout.quoted = true;
                layout.open_since = line_no;
            }
            '(' | '[' | '{' => {
                layout.delimiters.push(c);
                layout.delimiter_lines.push(line_no);
            }
            ')' | ']' | '}' => {
                let expected = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                layout.delimiter_lines.pop();
                if layout.delimiters.pop() != Some(expected) {
                    return Err(format!("line {}: unbalanced source delimiter", line_no + 1));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

// NML has its own lexical modes. In particular, '<' inside a binding or a
// quoted attribute is not a tag. Keep the modes across lines so a multiline
// attribute list cannot accidentally close the view or change indentation.
pub(super) struct MarkupLayout {
    base: usize,
    nesting: usize,
    tag: Option<MarkupTag>,
    binding: Option<MarkupBinding>,
    // Literal text follows the last tag or binding.
    literal: bool,
    // Where the root element ended in the last line.
    root_end: Option<usize>,
}
#[derive(Default)]
struct MarkupTag {
    closing: bool,
    quoted: bool,
    slash: bool,
}
struct MarkupBinding {
    braces: usize,
    quoted: bool,
    comment: bool,
}
impl MarkupLayout {
    pub(super) fn new(base: usize) -> Self {
        Self {
            base,
            nesting: 0,
            tag: None,
            binding: None,
            literal: false,
            root_end: None,
        }
    }
    /// Whether the white space at the end of the last line belongs to a string or to
    /// literal text.
    pub(super) fn ends_in_text(&self) -> bool {
        self.literal
            || self.tag.as_ref().is_some_and(|tag| tag.quoted)
            || self.binding.as_ref().is_some_and(|binding| binding.quoted)
    }
    pub(super) fn finished(&self) -> bool {
        self.nesting == 0 && self.tag.is_none() && self.binding.is_none()
    }
    /// Reads a trimmed line of the view. If the `}` that ends the view is on it,
    /// returns where. It follows the root element, on its own line or behind it.
    pub(super) fn closing_brace(&mut self, line: &str) -> Result<Option<usize>> {
        let end = if self.finished() && line.starts_with('}') {
            0
        } else {
            self.line(line)?;
            match self.root_end {
                Some(end) => end,
                None => return Ok(None),
            }
        };
        let rest = line[end..].trim_start();
        Ok(rest.starts_with('}').then(|| line.len() - rest.len()))
    }
    // Returns indentation and whether this line contains continuation data
    // whose whitespace must not be rewritten. Nexa's NML lexer retains the
    // internal whitespace of multiline text and string tokens.
    pub(super) fn line(&mut self, text: &str) -> Result<(usize, bool)> {
        let mut depth = self.base + 1 + self.nesting;
        let preserve = self.binding.is_some()
            || self.tag.as_ref().is_some_and(|tag| tag.quoted)
            || (self.tag.is_none() && !text.starts_with('<') && !text.starts_with('{'));
        if self.tag.is_some() && !text.starts_with('>') && !text.starts_with("/>") {
            depth += 1;
        }
        let mut leading = self.tag.is_none() && self.binding.is_none();
        let mut i = 0;
        self.root_end = None;
        while i < text.len() {
            let tail = &text[i..];
            if let Some(binding) = self.binding.as_mut() {
                if binding.comment {
                    if tail.starts_with("**/") {
                        binding.comment = false;
                        i += 3;
                    } else {
                        i += tail.chars().next().unwrap().len_utf8();
                    }
                    continue;
                }
                if !binding.quoted && tail.starts_with("/**") {
                    binding.comment = true;
                    i += 3;
                    continue;
                }
                let c = tail.chars().next().unwrap();
                i += c.len_utf8();
                if binding.quoted && c == '\\' {
                    if let Some(c) = text[i..].chars().next() {
                        i += c.len_utf8();
                    }
                    continue;
                }
                if c == '"' {
                    binding.quoted = !binding.quoted;
                }
                if !binding.quoted {
                    if c == '{' {
                        binding.braces += 1;
                    }
                    if c == '}' {
                        binding.braces -= 1;
                        if binding.braces == 0 {
                            self.binding = None;
                            self.literal = false;
                        }
                    }
                }
                continue;
            }
            let c = tail.chars().next().unwrap();
            i += c.len_utf8();
            if let Some(tag) = self.tag.as_mut() {
                if tag.quoted {
                    if c == '\\' {
                        if let Some(c) = text[i..].chars().next() {
                            i += c.len_utf8();
                        }
                    } else if c == '"' {
                        tag.quoted = false;
                    }
                    continue;
                }
                match c {
                    '"' => {
                        tag.quoted = true;
                        tag.slash = false;
                    }
                    '{' => {
                        tag.slash = false;
                        self.binding = Some(MarkupBinding {
                            braces: 1,
                            quoted: false,
                            comment: false,
                        });
                    }
                    '>' => {
                        self.literal = false;
                        let tag = self.tag.take().ok_or("missing NML tag")?;
                        if tag.closing {
                            self.nesting = self
                                .nesting
                                .checked_sub(1)
                                .ok_or("unexpected NML closing tag")?;
                        } else if !tag.slash {
                            self.nesting += 1;
                        }
                        if self.nesting == 0 {
                            self.root_end = Some(i);
                        }
                    }
                    c if c.is_whitespace() => {}
                    c => tag.slash = c == '/',
                }
                continue;
            }
            if c == '<' {
                let closing = text[i..].starts_with('/');
                if closing && leading {
                    depth = depth.checked_sub(1).ok_or("unexpected NML closing tag")?;
                } else {
                    leading = false;
                }
                self.tag = Some(MarkupTag {
                    closing,
                    ..Default::default()
                });
            } else if c == '{' {
                leading = false;
                self.binding = Some(MarkupBinding {
                    braces: 1,
                    quoted: false,
                    comment: false,
                });
            } else if !c.is_whitespace() {
                leading = false;
                self.literal = true;
            }
        }
        Ok((depth, preserve))
    }
}

/// Produces the canonical line indentation and code-token spacing. It does not
/// rewrite the spelling of literals or text inside NML.
pub fn format(source: &str) -> Result<String> {
    Ok(format_spelled(source)?.0)
}

/// The formatted source, and the source itself with every `elseif` written as `else if`
/// if it has any.
fn format_spelled(source: &str) -> Result<(String, Option<String>)> {
    let mut short = BTreeSet::new();
    let formatted = lay_out(source, &mut short)?;
    if short.is_empty() {
        return Ok((formatted, None));
    }
    // `elseif` is another way to write `else if`. Its lines are laid out again, since the
    // longer form can also stand at another place.
    let mut rewritten = String::with_capacity(source.len());
    for (number, line) in source.split_inclusive('\n').enumerate() {
        let mut rest = 0;
        for at in short_forms(line).filter(|_| short.contains(&number)) {
            rewritten.push_str(&line[rest..at]);
            rewritten.push_str("else if");
            rest = at + "elseif".len();
        }
        rewritten.push_str(&line[rest..]);
    }
    let formatted = lay_out(&rewritten, &mut BTreeSet::new())?;
    Ok((formatted, Some(rewritten)))
}

/// Positions of the keyword `elseif` in a line of code.
fn short_forms(line: &str) -> impl Iterator<Item = usize> + '_ {
    let mut previous = "}";
    pieces(line).into_iter().filter_map(move |token| {
        let keyword = token == "elseif" && previous == "}";
        previous = token;
        keyword.then(|| token.as_ptr() as usize - line.as_ptr() as usize)
    })
}

fn lay_out(source: &str, short: &mut BTreeSet<usize>) -> Result<String> {
    // Some editors start a UTF-8 file with a byte order mark. It is not source.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut layout = Layout::default();
    let mut output = String::new();
    let mut lines = source.lines().enumerate().peekable();
    let mut pending = VecDeque::new();
    let hints = hint_blocks(source);
    while let Some((line_no, original)) = pending.pop_front().or_else(|| lines.next()) {
        let open_string = layout.markup.is_none() && ends_in_string(original);
        let text = if open_string {
            original.trim_start()
        } else {
            original.trim()
        };
        // Foreign source owns its relative indentation and comment syntax.
        // Only a #end at the outer directive level closes this block.
        if layout
            .directives
            .last()
            .is_some_and(|d| matches!(d.as_str(), "scriptrun" | "vmrun"))
        {
            let depth = layout.delimiters.len() + layout.directives.len();
            let outer = "\t".repeat(depth - 1);
            let inner = "\t".repeat(depth);
            if original
                .strip_prefix(outer.as_str())
                .is_some_and(|line| line == "#end")
            {
                // The ordinary directive logic below closes the block.
            } else {
                if !text.is_empty() && !original.starts_with(&inner) {
                    return Err(format!(
                        "line {}: foreign source requires outer tab indentation",
                        line_no + 1
                    ));
                }
                output.push_str(original);
                output.push('\n');
                continue;
            }
        }
        if layout.directive_comment {
            output.push_str(original);
            output.push('\n');
            let mut quoted = false;
            super::directives::code_line(original, &mut layout.directive_comment, &mut quoted);
            continue;
        }
        if layout.continuation {
            output.push_str(original);
            output.push('\n');
            code_delimiters(&mut layout, original, line_no)?;
            layout.continuation = layout.comment || layout.quoted;
            open_view(&mut layout);
            continue;
        }
        if text.is_empty() {
            if layout.markup.as_ref().is_some_and(|m| !m.finished()) {
                output.push_str(original);
            }
            output.push('\n');
            continue;
        }
        let mut depth = layout.delimiters.len() + layout.directives.len();
        let mut formatted = text.to_owned();
        // Such lines are not code, but a comment may open on one.
        let not_code = layout.markup.is_none()
            && (text.starts_with('#')
                || layout.directives.last().is_some_and(|d| raw_directive(d)));
        let mut opens_comment = false;
        // Foreign blocks take their lines as they are.
        if not_code && !text.starts_with("#scriptrun") && !text.starts_with("#vmrun") {
            let mut quoted = false;
            super::directives::code_line(text, &mut opens_comment, &mut quoted);
        }
        if layout.markup.is_some() {
            if text.starts_with('}') && layout.markup.as_ref().unwrap().finished() {
                // The view has ended: the line is code again.
                layout.markup = None;
                pending.push_front((line_no, original));
                continue;
            } else {
                let (indent, preserve) = layout
                    .markup
                    .as_mut()
                    .unwrap()
                    .line(text)
                    .map_err(|error| format!("line {}: {error}", line_no + 1))?;
                depth = indent;
                // The `}` of the view may follow its root on the same line.
                if let Some(end) = layout.markup.as_ref().unwrap().root_end {
                    let rest = text[end..].trim_start();
                    if rest.starts_with('}') {
                        if preserve {
                            let lead = original.len() - original.trim_start().len();
                            output.push_str(&original[..lead + end]);
                        } else {
                            output.push_str(&"\t".repeat(depth));
                            output.push_str(&text[..end]);
                        }
                        output.push('\n');
                        pending.push_front((line_no, rest));
                        continue;
                    }
                }
                if preserve {
                    output.push_str(original);
                    output.push('\n');
                    continue;
                }
                // Preserve trailing whitespace on a line ending in literal NML
                // text. It can be part of a multiline text token.
                let markup = layout.markup.as_ref().unwrap();
                if markup.ends_in_text()
                    || (markup.tag.is_none()
                        && markup.binding.is_none()
                        && markup.nesting > 0
                        && !text.ends_with('>')
                        && !text.ends_with('}'))
                {
                    formatted = original.trim_start().to_owned();
                }
            }
        } else if let Some(rest) = text.strip_prefix('#') {
            // A comment may follow the name without a space.
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let end = rest[..end].find("/**").unwrap_or(end);
            let (name, operand) = rest.split_at(end);
            let operand = operand.trim();
            if name == "end" {
                layout.directive_lines.pop();
                if layout.directives.pop().is_none() {
                    return Err(format!("line {}: unmatched #end", line_no + 1));
                }
                depth = depth.saturating_sub(1);
            } else if branch_directive(name) {
                depth = depth.checked_sub(1).ok_or_else(|| {
                    format!("line {}: unmatched directive alternative", line_no + 1)
                })?;
            } else if opening_directive(name) || hints.contains(&line_no) {
                if matches!(name, "scriptrun" | "vmrun") && !layout.delimiters.is_empty() {
                    return Err(format!(
                        "line {}: foreign block must be at module scope",
                        line_no + 1
                    ));
                }
                layout.directives.push(name.into());
                layout.directive_lines.push(line_no);
            }
            // Registry/assembly operands have their own lexical conventions.
            if !matches!(
                name,
                "registryl"
                    | "dynlibl"
                    | "opcodel"
                    | "anlang"
                    | "scriptrun"
                    | "vmrun"
                    | "file"
                    | "export"
            ) && !operand.is_empty()
                && !opens_comment
            {
                if has_unsupported_comment(operand) {
                    return Err(unsupported_comment(line_no));
                }
                formatted = format!("#{name} {}", spacing(operand));
            }
        } else if layout.directives.last().is_some_and(|d| raw_directive(d)) {
            // Component declarations in a registry indent their members.
            if layout.directives.last().is_some_and(|d| d == "registry") {
                if text.starts_with('}') {
                    layout.declaration = layout.declaration.saturating_sub(1);
                }
                depth += layout.declaration;
                let code = text.split("/**").next().unwrap_or(text).trim_end();
                if code.ends_with('{') {
                    layout.declaration += 1;
                }
            }
            // Registry and assembly have their own operand grammar. Resource
            // declarations use normal Nexa types, assignment and string tokens.
            if layout.directives.last().is_some_and(|d| d == "embed") {
                if has_unsupported_comment(text) {
                    return Err(unsupported_comment(line_no));
                }
                formatted = spacing(text);
            }
        } else {
            if short_forms(text).next().is_some() {
                short.insert(line_no);
            }
            if !layout
                .delimiters
                .last()
                .is_some_and(|c| matches!(*c, '(' | '['))
            {
                let brace_follows =
                    pending.is_empty() && lines.peek().is_some_and(|(_, next)| next.trim() == "{");
                if let Some(parts) = split_code_line(text, brace_follows) {
                    for part in parts.into_iter().rev() {
                        pending.push_front((line_no, part));
                    }
                    continue;
                }
            }
            depth = depth.saturating_sub(leading_closers(text));
            if text == "{" {
                return Err(format!(
                    "line {}: opening brace has no supported header",
                    line_no + 1
                ));
            }
            let mut joined = None;
            if text == "}"
                && pending.is_empty()
                && lines
                    .peek()
                    .is_some_and(|(_, next)| pieces(next).first() == Some(&"else"))
            {
                let (number, next) = lines.next().unwrap();
                let next = next.trim();
                let brace_follows = lines.peek().is_some_and(|(_, n)| n.trim() == "{");
                // What else is on that line is split off as usual.
                let parts = split_code_line(next, brace_follows).unwrap_or_else(|| vec![next]);
                // Only these forms move up: `else /** c **/ {` has always stayed below.
                let moves = matches!(
                    pieces(parts[0]).as_slice(),
                    ["else", "{"] | ["else", "{", "}"] | ["else", "if", .., "{"]
                );
                if moves {
                    for part in parts[1..].iter().rev() {
                        pending.push_front((number, *part));
                    }
                    joined = Some(format!("}} {}", parts[0]));
                } else {
                    pending.push_front((number, next));
                }
            }
            // A brace on its own line belongs to the header above it.
            let code = joined.as_deref().unwrap_or(text);
            if pending.is_empty()
                && !open_string
                && block_header(&pieces(code))
                && !code.ends_with('{')
                && !code.ends_with(';')
                && lines.peek().is_some_and(|(_, next)| next.trim() == "{")
            {
                joined = Some(format!("{code} {{"));
                lines.next();
            }
            let code = joined.as_deref().unwrap_or(text);
            formatted = spacing(code);
            code_delimiters(&mut layout, code, line_no)?;
            layout.continuation = layout.comment || layout.quoted;
            open_view(&mut layout);
        }
        output.push_str(&"\t".repeat(depth));
        output.push_str(&formatted);
        output.push('\n');
        if opens_comment && !layout.directive_comment {
            layout.open_since = line_no;
        }
        layout.directive_comment = opens_comment;
    }
    if layout.comment || layout.quoted || layout.directive_comment {
        return Err(format!(
            "line {}: unterminated comment or string",
            layout.open_since + 1
        ));
    }
    if !layout.delimiters.is_empty() || !layout.directives.is_empty() || layout.markup.is_some() {
        // The innermost opener that is still waiting for its end.
        let open = layout
            .delimiter_lines
            .last()
            .max(layout.directive_lines.last());
        return Err(match open {
            Some(line) => format!("line {}: unclosed source block", line + 1),
            None => "unclosed source block".into(),
        });
    }
    Ok(output)
}

/// Rejects a source whose line layout differs from the shared formatter. Both `elseif`
/// and `else if` are accepted.
pub fn check(source: &str) -> Result<()> {
    let (formatted, rewritten) = format_spelled(source)?;
    let mut actual = rewritten.as_deref().unwrap_or(source).lines();
    let mut expected = formatted.lines();
    let mut line = 1;
    loop {
        match (actual.next(), expected.next()) {
            (None, None) => return Ok(()),
            (Some(a), Some(b)) if a == b => line += 1,
            _ => {
                return Err(format!(
                    "line {line}: noncanonical formatting; run nexac fmt"
                ))
            }
        }
    }
}
