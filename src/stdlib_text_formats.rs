//! Conservative text codecs. Neither HTML escaping nor INI parsing performs I/O.
use crate::{Result, Type, Value};
use std::collections::BTreeSet;

fn token(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b' '))
}

// Flat INI profile: section and key names are returned as separate columns, so
// a literal dot in a name cannot alias a different section/key pair.
pub(super) fn ini_decode(input: &str) -> Result<Value> {
    let mut section = "";
    let mut sections = BTreeSet::new();
    let mut keys = BTreeSet::new();
    let mut rows = Vec::new();
    for line in input.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if !token(name) || !sections.insert(name) {
                return Err("invalid or duplicate INI section".into());
            }
            section = name;
            continue;
        }
        let (key, value) = line.split_once('=').ok_or("invalid INI assignment")?;
        let (key, value) = (key.trim(), value.trim());
        if !token(key) || value.chars().any(char::is_control) || !keys.insert((section, key)) {
            return Err("invalid or duplicate INI key".into());
        }
        rows.push(super::string_slice(vec![
            section.to_owned(),
            key.to_owned(),
            value.to_owned(),
        ])?);
    }
    Value::make(super::slice(super::slice(Type::String)), rows)
}

pub(super) fn ini_encode(rows: &[Value]) -> Result<String> {
    let mut sections = BTreeSet::new();
    let mut keys = BTreeSet::new();
    let mut current = "";
    let mut out = String::new();
    for row in rows {
        let fields = super::sequence(row)?;
        if fields.len() != 3 {
            return Err("INI row must have three columns".into());
        }
        let (section, key, value) = (
            super::text(&fields[0])?,
            super::text(&fields[1])?,
            super::text(&fields[2])?,
        );
        if (!section.is_empty() && !token(section))
            || !token(key)
            || value.trim() != value
            || value.chars().any(char::is_control)
            || !keys.insert((section, key))
        {
            return Err("invalid or duplicate INI key".into());
        }
        if current != section {
            if section.is_empty() || !sections.insert(section) {
                return Err("INI sections must be contiguous".into());
            }
            super::append(&mut out, "[")?;
            super::append(&mut out, section)?;
            super::append(&mut out, "]\n")?;
            current = section;
        }
        super::append(&mut out, key)?;
        super::append(&mut out, "=")?;
        super::append(&mut out, value)?;
        super::append(&mut out, "\n")?;
    }
    Ok(out)
}

// Safe for HTML text and quoted attributes, not script, CSS or URL contexts.
pub(super) fn escape_html(input: &str) -> Result<String> {
    let mut out = String::new();
    for c in input.chars() {
        let mut buf = [0; 4];
        super::append(
            &mut out,
            match c {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                '\'' => "&#39;",
                '\0' => return Err("NUL in HTML text".into()),
                _ => c.encode_utf8(&mut buf),
            },
        )?;
    }
    Ok(out)
}

pub(super) fn ini_normalize(input: &str) -> Result<String> {
    let rows = ini_decode(input)?;
    ini_encode(super::sequence(&rows)?)
}

pub(super) fn ini_get(input: &str, section: &str, key: &str) -> Result<String> {
    let rows = ini_decode(input)?;
    for row in super::sequence(&rows)? {
        let fields = super::sequence(row)?;
        if super::text(&fields[0])? == section && super::text(&fields[1])? == key {
            return Ok(super::text(&fields[2])?.to_owned());
        }
    }
    Err("INI key not found".into())
}
