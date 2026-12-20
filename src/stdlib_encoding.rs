//! Bounded, platform-independent encodings; checksums are not authentication.
use crate::{data::MAX_COLLECTION, Result, MAX_TEXT};
use zeroize::Zeroizing;

const BASE58: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const BECH32: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";

pub(super) fn base58_encode(raw: &[u8]) -> Result<String> {
    if raw.len() > MAX_TEXT {
        return Err("base58 input limit".into());
    }
    let zeros = raw.iter().take_while(|&&b| b == 0).count();
    // A nonzero byte contributes fewer than two base58 digits. Bound scratch
    // by the representable output, and check each extension before retaining it.
    let capacity = (raw.len() - zeros).saturating_mul(2).min(MAX_TEXT - zeros);
    let mut digits = Zeroizing::new(Vec::<u8>::with_capacity(capacity));
    // Least-significant digit first. The dispatcher charges conversion work.
    for &byte in &raw[zeros..] {
        let mut carry = u32::from(byte);
        for digit in digits.iter_mut() {
            carry += u32::from(*digit) * 256;
            *digit = (carry % 58) as u8;
            carry /= 58;
        }
        while carry != 0 {
            if digits.len() >= MAX_TEXT - zeros {
                return Err("base58 output limit".into());
            }
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let mut out = String::with_capacity(zeros + digits.len());
    out.extend(std::iter::repeat_n('1', zeros));
    out.extend(digits.iter().rev().map(|&d| BASE58[d as usize] as char));
    Ok(out)
}

pub(super) fn base58_decode(text: &str) -> Result<Vec<u8>> {
    if text.len() > MAX_TEXT {
        return Err("base58 input limit".into());
    }
    let zeros = text.bytes().take_while(|&b| b == b'1').count();
    if zeros > MAX_COLLECTION {
        return Err("base58 output limit".into());
    }
    let mut raw = Zeroizing::new(Vec::<u8>::with_capacity(
        (text.len() - zeros).min(MAX_COLLECTION - zeros),
    ));
    for byte in text.bytes().skip(zeros) {
        let mut carry = BASE58
            .iter()
            .position(|&b| b == byte)
            .ok_or("invalid base58 digit")? as u32;
        for digit in raw.iter_mut() {
            carry += u32::from(*digit) * 58;
            *digit = (carry & 255) as u8;
            carry >>= 8;
        }
        while carry != 0 {
            if zeros + raw.len() >= MAX_COLLECTION {
                return Err("base58 output limit".into());
            }
            raw.push((carry & 255) as u8);
            carry >>= 8;
        }
    }
    let mut out = Vec::with_capacity(zeros + raw.len());
    out.resize(zeros, 0);
    out.extend(raw.iter().rev().copied());
    Ok(out)
}

fn polymod_step(check: u32, value: u8) -> u32 {
    let high = check >> 25;
    let mut next = ((check & 0x1ffffff) << 5) ^ u32::from(value);
    for (i, generator) in [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3]
        .iter()
        .enumerate()
    {
        if high & (1 << i) != 0 {
            next ^= *generator;
        }
    }
    next
}

fn hrp_check(hrp: &str) -> Result<u32> {
    if hrp.is_empty() || hrp.len() > 83 || !hrp.bytes().all(|b| (33..=126).contains(&b)) {
        return Err("invalid bech32 prefix".into());
    }
    let check = hrp.bytes().fold(1, |c, b| polymod_step(c, b >> 5));
    Ok(hrp
        .bytes()
        .fold(polymod_step(check, 0), |c, b| polymod_step(c, b & 31)))
}

fn check_constant(modern: bool) -> u32 {
    if modern {
        0x2bc830a3
    } else {
        1
    }
}

pub(super) fn bech32_encode(hrp: &str, words: &[u8], modern: bool) -> Result<String> {
    if hrp.len() + words.len() + 7 > 90 || words.iter().any(|&b| b > 31) {
        return Err("invalid bech32 length or word".into());
    }
    if hrp.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err("bech32 encoder requires lowercase prefix".into());
    }
    let mut check = words
        .iter()
        .fold(hrp_check(hrp)?, |c, &b| polymod_step(c, b));
    for _ in 0..6 {
        check = polymod_step(check, 0);
    }
    check ^= check_constant(modern);
    let mut out = hrp.to_owned();
    out.push('1');
    out.extend(words.iter().map(|&b| BECH32[b as usize] as char));
    for i in (0..6).rev() {
        out.push(BECH32[((check >> (i * 5)) & 31) as usize] as char);
    }
    Ok(out)
}

pub(super) fn bech32_decode(text: &str, expected_hrp: &str, modern: bool) -> Result<Vec<u8>> {
    if text.len() > 90
        || !text.is_ascii()
        || (text.bytes().any(|b| b.is_ascii_uppercase())
            && text.bytes().any(|b| b.is_ascii_lowercase()))
    {
        return Err("invalid bech32 case or length".into());
    }
    let lower = text.to_ascii_lowercase();
    let (hrp, data) = lower.rsplit_once('1').ok_or("missing bech32 separator")?;
    let mut check = hrp_check(hrp)?;
    if hrp != expected_hrp || data.len() < 6 {
        return Err("invalid bech32 prefix or checksum length".into());
    }
    let mut words = Vec::with_capacity(data.len());
    for byte in data.bytes() {
        let word = BECH32
            .iter()
            .position(|&b| b == byte)
            .ok_or("invalid bech32 digit")? as u8;
        words.push(word);
        check = polymod_step(check, word);
    }
    if check != check_constant(modern) {
        return Err("invalid bech32 checksum".into());
    }
    words.truncate(words.len() - 6);
    Ok(words)
}

pub(super) fn base58check_encode(raw: &[u8]) -> Result<String> {
    if raw.is_empty() || raw.len() > MAX_TEXT - 4 {
        return Err("base58check payload limit".into());
    }
    let checksum = super::hash::sha256(&super::hash::sha256(raw));
    let mut frame = Zeroizing::new(Vec::with_capacity(raw.len() + 4));
    frame.extend_from_slice(raw);
    frame.extend_from_slice(&checksum[..4]);
    base58_encode(&frame)
}

pub(super) fn base58check_decode(text: &str) -> Result<Vec<u8>> {
    let raw = Zeroizing::new(base58_decode(text)?);
    if raw.len() <= 4 {
        return Err("base58check payload limit".into());
    }
    let size = raw.len() - 4;
    let checksum = super::hash::sha256(&super::hash::sha256(&raw[..size]));
    if raw[size..] != checksum[..4] {
        return Err("invalid base58check checksum".into());
    }
    Ok(raw[..size].to_vec())
}
