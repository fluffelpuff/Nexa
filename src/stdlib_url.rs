//! Percent codec for individual URL components, not entire URLs or form bodies.
use crate::{Result, MAX_TEXT};

pub(super) fn encode(text: &str) -> Result<String> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for b in text.bytes() {
        let plain = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~');
        if out.len() + (if plain { 1 } else { 3 }) > MAX_TEXT {
            return Err("string size limit".into());
        }
        if plain {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[(b >> 4) as usize]));
            out.push(char::from(HEX[(b & 15) as usize]));
        }
    }
    Ok(out)
}

pub(super) fn decode(text: &str) -> Result<String> {
    fn digit(b: u8) -> Result<u8> {
        char::from(b)
            .to_digit(16)
            .map(|d| d as u8)
            .ok_or_else(|| "invalid percent escape".into())
    }
    let mut input = text.bytes();
    let mut out = Vec::with_capacity(text.len());
    while let Some(b) = input.next() {
        if b == b'%' {
            let hi = digit(input.next().ok_or("incomplete percent escape")?)?;
            let lo = digit(input.next().ok_or("incomplete percent escape")?)?;
            out.push((hi << 4) | lo);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).map_err(|_| "invalid URL component UTF-8".into())
}

use ::url::Url;
use serde_json::{json, Value as J};

// Keep the pre-existing conservative HTTP(S) syntax policy as the single
// admission rule for both URL validation and URL parsing.
fn absolute(s: &str) -> Result<Url> {
    super::documents::input(s)?;
    if !super::validation::url(s) {
        return Err("invalid HTTP(S) URL".into());
    }
    let url = Url::parse(s).map_err(|_| "invalid URL")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URL credentials disabled".into());
    }
    Ok(url)
}

pub(super) fn parse(s: &str) -> Result<String> {
    let u = absolute(s)?;
    super::documents::write_json(
        &json!({"scheme":u.scheme(), "host":u.host_str(), "port":u.port(), "path":u.path(), "query":u.query(), "fragment":u.fragment()}),
    )
}

pub(super) fn normalize(s: &str) -> Result<String> {
    super::documents::output(absolute(s)?.to_string())
}

pub(super) fn build(s: &str) -> Result<String> {
    let v = super::documents::read_json(s)?;
    let m = v.as_object().ok_or("expected URL object")?;
    if m.keys().any(|k| {
        !matches!(
            k.as_str(),
            "scheme" | "host" | "port" | "path" | "query" | "fragment"
        )
    }) {
        return Err("unknown URL field".into());
    }
    let field = |key| {
        m.get(key)
            .and_then(J::as_str)
            .ok_or("missing URL string field")
    };
    let scheme = field("scheme")?;
    let host = field("host")?;
    let path = field("path")?;
    if !matches!(scheme, "http" | "https")
        || !path.starts_with('/')
        || host.contains(['/', '?', '#', '@', '\\'])
        || path.contains(['?', '#'])
    {
        return Err("invalid URL fields".into());
    }
    let mut raw = format!("{scheme}://{host}");
    if let Some(port) = m.get("port").filter(|p| !p.is_null()) {
        let port = port
            .as_u64()
            .filter(|n| *n <= 65535)
            .ok_or("invalid URL port")?;
        raw.push_str(&format!(":{port}"));
    }
    raw.push_str(path);
    for (key, separator) in [("query", '?'), ("fragment", '#')] {
        if let Some(value) = m.get(key).filter(|v| !v.is_null()) {
            let value = value.as_str().ok_or("invalid URL field")?;
            if value.contains('#') {
                return Err("unescaped URL delimiter".into());
            }
            raw.push(separator);
            raw.push_str(value);
        }
    }
    let parsed = absolute(&raw)?;
    if !parsed
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case(host))
    {
        return Err("invalid URL host field".into());
    }
    super::documents::output(parsed.to_string())
}

pub(super) fn resolve(base: &str, reference: &str) -> Result<String> {
    super::documents::input(reference)?;
    // Reject parser recovery that silently discards whitespace or interprets a
    // backslash as a slash. Percent escapes must be syntactically complete.
    if reference
        .bytes()
        .any(|b| !b.is_ascii() || b.is_ascii_control() || b == b' ' || b == b'\\')
    {
        return Err("invalid URL reference".into());
    }
    let mut bytes = reference.as_bytes().iter();
    while let Some(&b) = bytes.next() {
        if b == b'%'
            && !(bytes.next().is_some_and(u8::is_ascii_hexdigit)
                && bytes.next().is_some_and(u8::is_ascii_hexdigit))
        {
            return Err("invalid URL escape".into());
        }
    }
    let u = absolute(base)?
        .join(reference)
        .map_err(|_| "invalid relative URL")?;
    normalize(u.as_str())
}

pub(super) fn field(s: &str, kind: u8) -> Result<String> {
    let u = absolute(s)?;
    let value = match kind {
        0 => u.scheme().to_owned(),
        1 => u.host_str().ok_or("missing URL host")?.to_owned(),
        2 => u.path().to_owned(),
        3 => u.fragment().unwrap_or("").to_owned(),
        4 => u.origin().ascii_serialization(),
        _ => return Err("unknown URL field".into()),
    };
    super::documents::output(value)
}

pub(super) fn port(s: &str) -> Result<i64> {
    Ok(i64::from(
        absolute(s)?
            .port_or_known_default()
            .ok_or("missing URL port")?,
    ))
}

pub(super) fn parse_query(s: &str) -> Result<String> {
    super::documents::input(s)?;
    let s = s.strip_prefix('?').unwrap_or(s);
    let mut rows = Vec::new();
    if !s.is_empty() {
        for part in s.split('&') {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            rows.push([decode(&k.replace('+', " "))?, decode(&v.replace('+', " "))?]);
        }
    }
    super::documents::write_json(&json!(rows))
}

pub(super) fn build_query(s: &str) -> Result<String> {
    let v = super::documents::read_json(s)?;
    let rows = v.as_array().ok_or("expected URL query array")?;
    let mut out = String::new();
    for row in rows {
        let pair = row
            .as_array()
            .filter(|a| a.len() == 2)
            .ok_or("expected URL query pair")?;
        if !out.is_empty() {
            super::append(&mut out, "&")?;
        }
        super::append(
            &mut out,
            &encode(pair[0].as_str().ok_or("expected URL query text")?)?,
        )?;
        super::append(&mut out, "=")?;
        super::append(
            &mut out,
            &encode(pair[1].as_str().ok_or("expected URL query text")?)?,
        )?;
    }
    super::documents::output(out)
}
