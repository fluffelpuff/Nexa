//! Unicode regular expressions; no backreferences or look-around.
use crate::Result;
use regex::{Captures, Regex, RegexBuilder};

pub(super) fn compile(pattern: &str) -> Result<Regex> {
    RegexBuilder::new(pattern)
        .size_limit(usize::MAX)
        .dfa_size_limit(usize::MAX)
        .build()
        .map_err(|_| "invalid regex".into())
}

pub(super) fn find_all(re: &Regex, s: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for m in re.find_iter(s) {
        if out.len() == crate::data::MAX_COLLECTION {
            return Err("regex result exceeds slice format".into());
        }
        out.push(m.as_str().to_owned());
    }
    Ok(out)
}

pub(super) fn split(re: &Regex, s: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for field in re.split(s) {
        if out.len() == crate::data::MAX_COLLECTION {
            return Err("regex result exceeds slice format".into());
        }
        out.push(field.to_owned());
    }
    Ok(out)
}

pub(super) fn capture(re: &Regex, s: &str) -> Result<Vec<String>> {
    // Group zero is the entire match. Missing optional groups are empty strings.
    let mut out = Vec::new();
    let mut remaining = crate::data::MAX_VALUE_BYTES;
    if let Some(c) = re.captures(s) {
        for m in c.iter() {
            let text = m.map_or("", |m| m.as_str());
            if out.len() == crate::data::MAX_COLLECTION {
                return Err("regex result exceeds slice format".into());
            }
            remaining = remaining
                .checked_sub(text.len())
                .ok_or("regex result value size limit")?;
            out.push(text.to_owned());
        }
    }
    Ok(out)
}

// Stream literal spans and capture references separately. Each expansion is
// evaluated by regex itself (preserving $name, ${name} and $$ semantics), while
// the existing guest text check limits actual output, not a worst-case product.
fn append_expansion(out: &mut String, c: &Captures<'_>, replacement: &str) -> Result<()> {
    let mut pos = 0;
    while pos < replacement.len() {
        if replacement.as_bytes()[pos] != b'$' {
            let end = replacement[pos..]
                .find('$')
                .map_or(replacement.len(), |i| pos + i);
            super::append(out, &replacement[pos..end])?;
            pos = end;
            continue;
        }
        let start = pos;
        pos += 1;
        if replacement.as_bytes().get(pos) == Some(&b'$') {
            pos += 1;
        } else if replacement.as_bytes().get(pos) == Some(&b'{') {
            if let Some(close) = replacement[pos + 1..].find('}') {
                pos += 1 + close + 1;
            }
        } else {
            for ch in replacement[pos..].chars() {
                if !(ch.is_alphanumeric() || ch == '_') {
                    break;
                }
                pos += ch.len_utf8();
            }
        }
        let mut expanded = String::new();
        c.expand(&replacement[start..pos], &mut expanded);
        super::append(out, &expanded)?;
    }
    Ok(())
}

pub(super) fn replace(re: &Regex, s: &str, replacement: &str, all: bool) -> Result<String> {
    let mut out = String::new();
    let mut end = 0;
    for c in re.captures_iter(s) {
        let m = c.get(0).ok_or("missing regex match")?;
        super::append(&mut out, &s[end..m.start()])?;
        append_expansion(&mut out, &c, replacement)?;
        end = m.end();
        if !all {
            break;
        }
    }
    super::append(&mut out, &s[end..])?;
    Ok(out)
}
