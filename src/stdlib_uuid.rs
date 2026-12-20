//! UUID operations using the existing parser and trusted entropy adapter.
use super::validation::{uuid_format, uuid_parse, uuid_v4};
use crate::trusted_entropy;
use crate::Result;
use sha1::{Digest, Sha1};

pub(super) fn v4() -> Result<String> {
    uuid_v4(&trusted_entropy::random::<16>()?[..])
}

// SHA-1 is mandated for UUIDv5 name derivation. It is not exposed as a
// general-purpose cryptographic hash or used for authentication.
pub(super) fn v5(namespace: &str, name: &str) -> Result<String> {
    super::documents::input(name)?;
    let mut digest = Sha1::new();
    digest.update(uuid_parse(namespace)?);
    digest.update(name.as_bytes());
    let mut raw = [0; 16];
    raw.copy_from_slice(&digest.finalize()[..16]);
    raw[6] = (raw[6] & 15) | 0x50;
    raw[8] = (raw[8] & 63) | 0x80;
    uuid_format(&raw)
}

pub(super) fn v7(ms: i64) -> Result<String> {
    if !(0..(1i64 << 48)).contains(&ms) {
        return Err("UUIDv7 timestamp out of range".into());
    }
    let mut raw = trusted_entropy::random::<16>()?;
    raw[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    raw[6] = (raw[6] & 15) | 0x70;
    raw[8] = (raw[8] & 63) | 0x80;
    uuid_format(&raw[..])
}

pub(super) fn version(s: &str) -> Result<i64> {
    let raw = uuid_parse(s)?;
    if raw[8] & 0xc0 != 0x80 {
        return Err("not an RFC UUID variant".into());
    }
    Ok(i64::from(raw[6] >> 4))
}

pub(super) fn variant(s: &str) -> Result<String> {
    let b = uuid_parse(s)?[8];
    Ok(if b & 0x80 == 0 {
        "ncs"
    } else if b & 0xc0 == 0x80 {
        "rfc9562"
    } else if b & 0xe0 == 0xc0 {
        "microsoft"
    } else {
        "future"
    }
    .to_owned())
}

pub(super) fn timestamp(s: &str) -> Result<i64> {
    let raw = uuid_parse(s)?;
    if raw[8] & 0xc0 != 0x80 {
        return Err("not an RFC UUID variant".into());
    }
    match raw[6] >> 4 {
        7 => {
            let mut b = [0; 8];
            b[2..].copy_from_slice(&raw[..6]);
            Ok(i64::from_be_bytes(b))
        }
        1 | 6 => {
            // v1/v6 use 100 ns Gregorian ticks, not Unix milliseconds.
            let ticks = if raw[6] >> 4 == 1 {
                (u64::from(u16::from_be_bytes([raw[6], raw[7]]) & 0x0fff) << 48)
                    | (u64::from(u16::from_be_bytes([raw[4], raw[5]])) << 32)
                    | u64::from(u32::from_be_bytes(
                        raw[..4].try_into().map_err(|_| "invalid UUID")?,
                    ))
            } else {
                (u64::from(u32::from_be_bytes(
                    raw[..4].try_into().map_err(|_| "invalid UUID")?,
                )) << 28)
                    | (u64::from(u16::from_be_bytes([raw[4], raw[5]])) << 12)
                    | u64::from(u16::from_be_bytes([raw[6], raw[7]]) & 0x0fff)
            };
            Ok((ticks as i64 - 122_192_928_000_000_000i64).div_euclid(10_000))
        }
        _ => Err("UUID has no supported timestamp".into()),
    }
}

pub(super) fn compare(a: &str, b: &str) -> Result<i64> {
    Ok(match uuid_parse(a)?.cmp(&uuid_parse(b)?) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    })
}
