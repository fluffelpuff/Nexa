//! XML 1.0 tree codec. DTDs and namespaces are outside this deliberately small profile.
use super::documents::{input, output, read_json, write_json};
use crate::Result;
use roxmltree::{Document, Node, ParsingOptions};
use serde_json::{json, Map, Value as J};

fn document(s: &str) -> Result<Document<'_>> {
    input(s)?;
    if s.contains("<!DOCTYPE") {
        return Err("XML DTD disabled".into());
    }
    let doc = Document::parse_with_options(
        s,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: u32::try_from(s.len().saturating_add(1)).unwrap_or(u32::MAX),
        },
    )
    .map_err(|_| "invalid XML document")?;
    for node in doc.descendants() {
        if node.is_element()
            && (node.tag_name().namespace().is_some()
                || node.attributes().any(|a| a.namespace().is_some())
                || node
                    .namespaces()
                    .any(|n| n.name().is_some() && n.name() != Some("xml") || n.name().is_none()))
        {
            return Err("XML namespace profile unsupported".into());
        }
        if node.is_element() {
            name(node.tag_name().name())?;
            for attr in node.attributes() {
                name(attr.name())?;
            }
        }
        if node.is_pi() {
            return Err("XML processing instructions unsupported".into());
        }
    }
    // The tree API has one root; don't silently drop document-level comments.
    if doc.root().children().any(|n| n.is_comment()) {
        return Err("XML document-level comments unsupported".into());
    }
    Ok(doc)
}

fn tree(n: Node<'_, '_>) -> Result<J> {
    enum Work<'a, 'input> {
        Visit(Node<'a, 'input>),
        Finish(String, Map<String, J>, usize),
    }
    let mut pending = vec![Work::Visit(n)];
    let mut values = Vec::new();
    while let Some(step) = pending.pop() {
        match step {
            Work::Visit(node) if node.is_text() => {
                values.push(J::String(node.text().unwrap_or("").to_owned()));
            }
            Work::Visit(node) if node.is_comment() => {
                values.push(json!({"comment": node.text().unwrap_or("")}));
            }
            Work::Visit(node) => {
                if !node.is_element() {
                    return Err("unsupported XML node".into());
                }
                let attrs: Map<String, J> = node
                    .attributes()
                    .map(|a| (a.name().to_owned(), J::String(a.value().to_owned())))
                    .collect();
                let children: Vec<_> = node.children().collect();
                pending.push(Work::Finish(
                    node.tag_name().name().to_owned(),
                    attrs,
                    children.len(),
                ));
                for child in children.into_iter().rev() {
                    pending.push(Work::Visit(child));
                }
            }
            Work::Finish(name, attributes, count) => {
                let start = values.len().checked_sub(count).ok_or("invalid XML tree")?;
                let children = values.split_off(start);
                values.push(json!({"name": name, "attributes": attributes, "children": children}));
            }
        }
    }
    values.pop().ok_or_else(|| "invalid XML tree".into())
}

pub(super) fn parse(s: &str) -> Result<String> {
    write_json(&tree(document(s)?.root_element())?)
}

fn legal(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
}

pub(super) fn escape(s: &str) -> Result<String> {
    input(s)?;
    let mut out = String::new();
    for c in s.chars() {
        if !legal(c) {
            return Err("invalid XML character".into());
        }
        let mut buf = [0; 4];
        super::append(
            &mut out,
            match c {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                '\'' => "&apos;",
                '\r' => "&#13;",
                '\n' => "&#10;",
                '\t' => "&#9;",
                _ => c.encode_utf8(&mut buf),
            },
        )?;
    }
    output(out)
}

pub(super) fn unescape(s: &str) -> Result<String> {
    input(s)?;
    if s.contains('<') {
        return Err("expected XML text, not markup".into());
    }
    let wrapped = format!("<v>{s}</v>");
    let doc = Document::parse_with_options(
        &wrapped,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: u32::try_from(wrapped.len().saturating_add(1)).unwrap_or(u32::MAX),
        },
    )
    .map_err(|_| "invalid XML escape")?;
    output(doc.root_element().text().unwrap_or("").to_owned())
}

fn name(s: &str) -> Result<&str> {
    // Restrict output names before concatenation; the parser validates XML syntax too.
    let mut chars = s.chars();
    if !chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
        || !chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
        || s == "xmlns"
    {
        return Err("unsupported XML name".into());
    }
    Ok(s)
}

fn push(out: &mut String, s: &str) -> Result<()> {
    if out.len().saturating_add(s.len()) > crate::MAX_TEXT {
        return Err("XML output limit".into());
    }
    out.push_str(s);
    Ok(())
}

// Formatting is opt-in. Whitespace-only text is retained in mixed content;
// only element-only indentation is changed in Format/Minify.
fn emit(v: &J, out: &mut String, depth: usize, mode: u8) -> Result<()> {
    enum Work<'a> {
        Visit(&'a J, usize, u8),
        Indent(usize),
        Close(&'a str, Option<usize>),
    }
    let mut pending = vec![Work::Visit(v, depth, mode)];
    while let Some(step) = pending.pop() {
        match step {
            Work::Indent(level) => {
                push(out, "\n")?;
                // The encoded document is capped by MAX_TEXT; avoid an unbounded
                // intermediate allocation for pretty-print indentation.
                for _ in 0..level {
                    push(out, "  ")?;
                }
            }
            Work::Close(tag, indent) => {
                if let Some(level) = indent {
                    push(out, "\n")?;
                    for _ in 0..level {
                        push(out, "  ")?;
                    }
                }
                push(out, "</")?;
                push(out, tag)?;
                push(out, ">")?;
            }
            Work::Visit(node, level, mode) => {
                if let Some(text) = node.as_str() {
                    push(out, &escape(text)?)?;
                    continue;
                }
                let m = node.as_object().ok_or("invalid XML tree node")?;
                if m.len() == 1 && m.contains_key("comment") {
                    let text = m["comment"].as_str().ok_or("invalid XML comment")?;
                    if text.contains("--") || text.ends_with('-') || !text.chars().all(legal) {
                        return Err("invalid XML comment".into());
                    }
                    push(out, "<!--")?;
                    push(out, text)?;
                    push(out, "-->")?;
                    continue;
                }
                if m.len() != 3 {
                    return Err("invalid XML tree fields".into());
                }
                let tag = name(
                    m.get("name")
                        .and_then(J::as_str)
                        .ok_or("missing XML name")?,
                )?;
                let attrs = m
                    .get("attributes")
                    .and_then(J::as_object)
                    .ok_or("missing XML attributes")?;
                let children = m
                    .get("children")
                    .and_then(J::as_array)
                    .ok_or("missing XML children")?;
                push(out, "<")?;
                push(out, tag)?;
                for (key, value) in attrs {
                    push(out, " ")?;
                    push(out, name(key)?)?;
                    push(out, "=\"")?;
                    push(
                        out,
                        &escape(value.as_str().ok_or("XML attribute must be text")?)?,
                    )?;
                    push(out, "\"")?;
                }
                if children.is_empty() {
                    push(out, "/>")?;
                    continue;
                }
                push(out, ">")?;
                let element_only = mode != 0
                    && children.iter().any(|child| child.get("name").is_some())
                    && children.iter().all(|child| {
                        child.as_str().is_none_or(|s| {
                            s.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
                        })
                    });
                pending.push(Work::Close(
                    tag,
                    if element_only && mode == 1 {
                        Some(level)
                    } else {
                        None
                    },
                ));
                for child in children.iter().rev() {
                    if element_only && child.is_string() {
                        continue;
                    }
                    pending.push(Work::Visit(
                        child,
                        level + 1,
                        if element_only { mode } else { 0 },
                    ));
                    if element_only && mode == 1 {
                        pending.push(Work::Indent(level + 1));
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn encode(s: &str) -> Result<String> {
    let v = read_json(s)?;
    if v.get("name").is_none() {
        return Err("XML root must be an element".into());
    }
    let mut out = String::new();
    emit(&v, &mut out, 0, 0)?;
    document(&out)?;
    Ok(out)
}

pub(super) fn format(s: &str, pretty: bool) -> Result<String> {
    let v = tree(document(s)?.root_element())?;
    let mut out = String::new();
    emit(&v, &mut out, 0, if pretty { 1 } else { 2 })?;
    document(&out)?;
    Ok(out)
}

pub(super) fn select(s: &str, path: &str) -> Result<String> {
    let doc = document(s)?;
    let mut parts = path
        .strip_prefix('/')
        .ok_or("expected absolute XML path")?
        .split('/');
    let root = parts.next().ok_or("empty XML path")?;
    name(root)?;
    let mut current = if doc.root_element().tag_name().name() == root {
        vec![doc.root_element()]
    } else {
        Vec::new()
    };
    for part in parts {
        name(part)?;
        current = current
            .into_iter()
            .flat_map(|node| {
                node.children()
                    .filter(move |c| c.is_element() && c.tag_name().name() == part)
            })
            .collect();
    }
    write_json(&J::Array(
        current.into_iter().map(tree).collect::<Result<_>>()?,
    ))
}

#[cfg(test)]
mod depth_tests {
    use super::*;

    #[test]
    fn xml_trees_beyond_former_depth_limit() {
        let xml = format!("{}text{}", "<a>".repeat(20), "</a>".repeat(20));
        let tree = parse(&xml).unwrap();
        assert_eq!(encode(&tree).unwrap(), xml);
        assert_eq!(format(&xml, false).unwrap(), xml);
    }
}
