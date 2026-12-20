//! Offline address and wallet encodings. No wallet state or network operations.
use super::encoding::{base58check_decode, base58check_encode, bech32_decode, bech32_encode};
use crate::Result;

fn network(name: &str) -> Result<(u8, u8, &'static str)> {
    match name {
        "mainnet" => Ok((0, 5, "bc")),
        "testnet" => Ok((111, 196, "tb")),
        "regtest" => Ok((111, 196, "bcrt")),
        _ => Err("unknown Bitcoin network".into()),
    }
}

fn convert(raw: &[u8], from: u32, to: u32, pad: bool) -> Result<Vec<u8>> {
    let (mut acc, mut bits) = (0u32, 0u32);
    let mask = (1 << to) - 1;
    let mut out = Vec::new();
    for &byte in raw {
        if u32::from(byte) >> from != 0 {
            return Err("invalid witness word".into());
        }
        // Only the pending bits need to be retained; both widths are at most 8.
        acc = ((acc & ((1 << bits) - 1)) << from) | u32::from(byte);
        bits += from;
        while bits >= to {
            bits -= to;
            out.push(((acc >> bits) & mask) as u8);
        }
    }
    if pad && bits != 0 {
        out.push(((acc << (to - bits)) & mask) as u8);
    } else if !pad && (bits >= from || ((acc << (to - bits)) & mask) != 0) {
        return Err("invalid witness padding".into());
    }
    Ok(out)
}

pub(super) fn legacy(name: &str, hash: &[u8], script: bool) -> Result<String> {
    if hash.len() != 20 {
        return Err("Bitcoin hash must contain 20 bytes".into());
    }
    let (pkh, sh, _) = network(name)?;
    let mut payload = vec![if script { sh } else { pkh }];
    payload.extend_from_slice(hash);
    base58check_encode(&payload)
}

fn witness_kind(version: u8, size: usize) -> Result<&'static str> {
    match (version, size) {
        (0, 20) => Ok("P2WPKH"),
        (0, 32) => Ok("P2WSH"),
        (1, 32) => Ok("P2TR"),
        _ => Err("unsupported Bitcoin witness version or length".into()),
    }
}

pub(super) fn witness(name: &str, version: i64, program: &[u8]) -> Result<String> {
    let version = u8::try_from(version).map_err(|_| "invalid Bitcoin witness version")?;
    witness_kind(version, program.len())?;
    let (_, _, hrp) = network(name)?;
    let mut words = vec![version];
    words.extend(convert(program, 8, 5, true)?);
    bech32_encode(hrp, &words, version != 0)
}

pub(super) fn kind(name: &str, address: &str) -> Result<&'static str> {
    let (pkh, sh, hrp) = network(name)?;
    if address.len() > 90 || !address.is_ascii() {
        return Err("invalid Bitcoin address".into());
    }
    let prefix = format!("{hrp}1");
    if address.to_ascii_lowercase().starts_with(prefix.as_str()) {
        for modern in [false, true] {
            if let Ok(words) = bech32_decode(address, hrp, modern) {
                let (&version, data) = words.split_first().ok_or("missing witness version")?;
                if modern != (version != 0) {
                    return Err("incorrect witness checksum variant".into());
                }
                return witness_kind(version, convert(data, 5, 8, false)?.len());
            }
        }
        return Err("invalid witness checksum".into());
    }
    let raw = base58check_decode(address)?;
    if raw.len() != 21 {
        return Err("invalid Bitcoin address length".into());
    }
    if raw[0] == pkh {
        Ok("P2PKH")
    } else if raw[0] == sh {
        Ok("P2SH")
    } else {
        Err("incorrect Bitcoin network".into())
    }
}

fn wif_prefix(name: &str) -> Result<u8> {
    match name {
        "mainnet" => Ok(0x80),
        "testnet" | "regtest" => Ok(0xef),
        _ => Err("unknown Bitcoin network".into()),
    }
}

fn check_scalar(raw: &[u8]) -> Result<()> {
    if raw.len() != 32 || k256::SecretKey::from_slice(raw).is_err() {
        return Err("invalid Bitcoin private scalar".into());
    }
    Ok(())
}

// WIF is a plaintext encoding, not encryption. The existing Base58 codec and
// guest value storage do not guarantee constant-time execution or secret erasure.
pub(super) fn wif_encode(
    name: &str,
    raw: &[u8],
    compressed: bool,
) -> Result<zeroize::Zeroizing<String>> {
    let prefix = wif_prefix(name)?;
    check_scalar(raw)?;
    let mut payload = zeroize::Zeroizing::new(Vec::with_capacity(34));
    payload.push(prefix);
    payload.extend_from_slice(raw);
    if compressed {
        payload.push(1);
    }
    base58check_encode(&payload).map(zeroize::Zeroizing::new)
}

pub(super) fn wif_decode(
    name: &str,
    encoded: &str,
    compressed: bool,
) -> Result<zeroize::Zeroizing<[u8; 32]>> {
    let prefix = wif_prefix(name)?;
    // Limit decoding work before invoking the generic Base58Check codec.
    let (text_len, payload_len) = if compressed { (52, 34) } else { (51, 33) };
    if encoded.len() != text_len {
        return Err("invalid WIF length".into());
    }
    let payload = zeroize::Zeroizing::new(base58check_decode(encoded)?);
    if payload.len() != payload_len || payload[0] != prefix {
        return Err("invalid WIF network or length".into());
    }
    if compressed && payload[33] != 1 {
        return Err("invalid WIF compression marker".into());
    }
    check_scalar(&payload[1..33])?;
    let mut scalar = zeroize::Zeroizing::new([0u8; 32]);
    scalar.copy_from_slice(&payload[1..33]);
    Ok(scalar)
}

const HARDENED: i64 = 1 << 31;
const MAX_PATH_DEPTH: usize = 255;
const MAX_PATH_LEN: usize = 1 + MAX_PATH_DEPTH * 12;

pub(super) fn wallet_path(
    name: &str,
    purpose: i64,
    account: i64,
    change: i64,
    index: i64,
) -> Result<String> {
    let coin = match name {
        "mainnet" => 0,
        "testnet" | "regtest" => 1,
        _ => return Err("unknown Bitcoin network".into()),
    };
    if !matches!(purpose, 44 | 49 | 84 | 86)
        || !(0..HARDENED).contains(&account)
        || !matches!(change, 0 | 1)
        || !(0..HARDENED).contains(&index)
    {
        return Err("invalid Bitcoin wallet path component".into());
    }
    Ok(format!("m/{purpose}'/{coin}'/{account}'/{change}/{index}"))
}

pub(super) fn parse_path(path: &str) -> Result<Vec<i64>> {
    if path.len() > MAX_PATH_LEN {
        return Err("Bitcoin path length limit".into());
    }
    if path == "m" {
        return Ok(Vec::new());
    }
    let tail = path
        .strip_prefix("m/")
        .ok_or("expected absolute Bitcoin derivation path")?;
    let mut out = Vec::new();
    for component in tail.split('/') {
        if out.len() == MAX_PATH_DEPTH {
            return Err("Bitcoin path depth limit".into());
        }
        let (digits, hardened) = match component
            .strip_suffix('\'')
            .or_else(|| component.strip_suffix('h'))
        {
            Some(digits) => (digits, true),
            None => (component, false),
        };
        if digits.is_empty()
            || digits.len() > 10
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || (digits.len() > 1 && digits.starts_with('0'))
        {
            return Err("invalid Bitcoin path index".into());
        }
        let index = digits
            .parse::<i64>()
            .map_err(|_| "invalid Bitcoin path index")?;
        if !(0..HARDENED).contains(&index) {
            return Err("Bitcoin path index out of range".into());
        }
        out.push(index + if hardened { HARDENED } else { 0 });
    }
    Ok(out)
}
