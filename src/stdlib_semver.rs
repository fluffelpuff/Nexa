//! SemVer precedence ignores build metadata and never converts version numbers to machine integers.
use crate::Result;
use std::cmp::Ordering;

pub(super) struct Version<'a> {
    pub core: [&'a str; 3],
    pub pre: Option<&'a str>,
    pub build: Option<&'a str>,
}

fn numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn canonical_number(s: &str) -> bool {
    numeric(s) && (s.len() == 1 || !s.starts_with('0'))
}

fn identifiers(s: &str, prerelease: bool) -> bool {
    s.split('.').all(|part| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && (!prerelease || !numeric(part) || canonical_number(part))
    })
}

pub(super) fn parse(text: &str) -> Result<Version<'_>> {
    let (version, build) = match text.split_once('+') {
        Some((v, b)) if identifiers(b, false) => (v, Some(b)),
        Some(_) => return Err("invalid semantic version build metadata".into()),
        None => (text, None),
    };
    let (core, pre) = match version.split_once('-') {
        Some((v, p)) if identifiers(p, true) => (v, Some(p)),
        Some(_) => return Err("invalid semantic version prerelease".into()),
        None => (version, None),
    };
    let mut parts = core.split('.');
    let core = [
        parts.next().unwrap_or(""),
        parts.next().unwrap_or(""),
        parts.next().unwrap_or(""),
    ];
    if parts.next().is_some() || !core.iter().all(|s| canonical_number(s)) {
        return Err("invalid semantic version core".into());
    }
    Ok(Version { core, pre, build })
}

fn compare_number(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

pub(super) fn compare(a: &Version<'_>, b: &Version<'_>) -> Ordering {
    for (x, y) in a.core.iter().zip(b.core.iter()) {
        let order = compare_number(x, y);
        if order != Ordering::Equal {
            return order;
        }
    }
    let (a, b) = match (a.pre, b.pre) {
        (None, None) => return Ordering::Equal,
        (None, Some(_)) => return Ordering::Greater,
        (Some(_), None) => return Ordering::Less,
        (Some(a), Some(b)) => (a, b),
    };
    let (mut a, mut b) = (a.split('.'), b.split('.'));
    loop {
        let order = match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => match (numeric(x), numeric(y)) {
                (true, true) => compare_number(x, y),
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                (false, false) => x.cmp(y),
            },
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}
