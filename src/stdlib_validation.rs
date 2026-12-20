//! Conservative ASCII syntax checks. No DNS, sockets, clock or identity proof.
use crate::Result;
use std::net::{Ipv4Addr, Ipv6Addr};

pub(super) fn ipv4(s: &str) -> bool {
    s.parse::<Ipv4Addr>().is_ok()
}

pub(super) fn ipv6(s: &str) -> bool {
    s.parse::<Ipv6Addr>().is_ok()
}

pub(super) fn hostname(s: &str) -> bool {
    let s = s.strip_suffix('.').unwrap_or(s);
    !s.is_empty()
        && s.len() <= 253
        && s.split('.').all(|label| {
            let b = label.as_bytes();
            !b.is_empty()
                && b.len() <= 63
                && b[0].is_ascii_alphanumeric()
                && b[b.len() - 1].is_ascii_alphanumeric()
                && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
        })
}

pub(super) fn domain(s: &str) -> bool {
    let s = s.strip_suffix('.').unwrap_or(s);
    hostname(s)
        && s.contains('.')
        && s.rsplit('.')
            .next()
            .is_some_and(|label| label.bytes().any(|b| b.is_ascii_alphabetic()))
}

pub(super) fn email(s: &str) -> bool {
    if s.len() > 254 {
        return false;
    }
    let Some((local, host)) = s.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && local.len() <= 64
        && !host.ends_with('.')
        && domain(host)
        && local.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&b))
        })
}

// Deliberately validate only absolute HTTP(S) URLs without credentials. A syntax
// check is not an SSRF policy; callers must enforce network authorization separately.
pub(super) fn url(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let split = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(split);
    let (host_ok, port) = if let Some(after) = authority.strip_prefix('[') {
        let Some((addr, suffix)) = after.split_once(']') else {
            return false;
        };
        let port = if suffix.is_empty() {
            None
        } else if let Some(p) = suffix.strip_prefix(':') {
            Some(p)
        } else {
            return false;
        };
        (ipv6(addr), port)
    } else {
        let (host, port) = match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        };
        // Do not accept legacy numeric IPv4 spellings interpreted differently by browsers.
        let last = host
            .strip_suffix('.')
            .unwrap_or(host)
            .rsplit('.')
            .next()
            .unwrap_or("");
        let numeric = last.bytes().all(|b| b.is_ascii_digit())
            || last.starts_with("0x")
            || last.starts_with("0X");
        (ipv4(host) || (!numeric && hostname(host)), port)
    };
    if !host_ok
        || port.is_some_and(|p| {
            p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || p.parse::<u16>().is_err()
        })
    {
        return false;
    }
    let bytes = tail.as_bytes();
    let mut i = 0;
    let mut fragment = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%' {
            if i + 2 >= bytes.len()
                || !bytes[i + 1].is_ascii_hexdigit()
                || !bytes[i + 2].is_ascii_hexdigit()
            {
                return false;
            }
            i += 3;
            continue;
        }
        if b == b'#' {
            if fragment {
                return false;
            }
            fragment = true;
        } else if !b.is_ascii_alphanumeric() && !b"-._~!$&'()*+,;=:@/?".contains(&b) {
            return false;
        }
        i += 1;
    }
    true
}

pub(super) fn uuid_parse(s: &str) -> Result<[u8; 16]> {
    let input = s.as_bytes();
    if input.len() != 36 {
        return Err("invalid UUID length".into());
    }
    let mut out = [0u8; 16];
    let mut n = 0;
    for (i, &b) in input.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return Err("invalid UUID separator".into());
            }
            continue;
        }
        let digit = (b as char).to_digit(16).ok_or("invalid UUID digit")? as u8;
        out[n / 2] = (out[n / 2] << 4) | digit;
        n += 1;
    }
    Ok(out)
}

pub(super) fn uuid_format(raw: &[u8]) -> Result<String> {
    if raw.len() != 16 {
        return Err("invalid UUID byte length".into());
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(36);
    for (i, &b) in raw.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 15) as usize] as char);
    }
    Ok(out)
}

// This sets the version and variant bits; the caller must provide 16 secure random bytes.
pub(super) fn uuid_v4(raw: &[u8]) -> Result<String> {
    let mut bytes: [u8; 16] = raw.try_into().map_err(|_| "invalid UUID byte length")?;
    bytes[6] = (bytes[6] & 15) | 0x40;
    bytes[8] = (bytes[8] & 63) | 0x80;
    uuid_format(&bytes)
}
