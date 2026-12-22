//! Shared variable-width unsigned encoding for structural lengths and indices.
use super::{Reader, Result};

// UINT8 uses the existing byte tag; wider unsigned wire tags are reserved
// for structural unsigned values, not yet general language types.
const INDEX_TAGS: [u8; 7] = [0x0b, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27];
pub(super) fn write_index(out: &mut Vec<u8>, value: usize) {
    write(out, value as u64);
}

pub(super) fn write(out: &mut Vec<u8>, value: u64) {
    let bytes = value.to_le_bytes();
    let significant = bytes.iter().rposition(|b| *b != 0).map_or(1, |i| i + 1);
    let width = significant.next_power_of_two();
    out.push(INDEX_TAGS[width.trailing_zeros() as usize]);
    out.extend_from_slice(&bytes[..width]);
}

pub(super) fn read_index(r: &mut Reader<'_>) -> Result<usize> {
    usize::try_from(read(r)?).map_err(|_| "UINT index exceeds platform capacity".into())
}

pub(super) fn read(r: &mut Reader<'_>) -> Result<u64> {
    let tag = r.byte()?;
    let exponent = INDEX_TAGS
        .iter()
        .position(|t| *t == tag)
        .ok_or("invalid UINT index tag")?;
    let width = 1usize << exponent;
    let bytes = r.take(width)?;
    if width > 1 && bytes[width / 2..].iter().all(|b| *b == 0) {
        return Err("nonminimal UINT index".into());
    }
    let mut native = [0u8; 8];
    let n = width.min(native.len());
    if bytes[n..].iter().any(|b| *b != 0) {
        return Err("UINT index exceeds 64 bits".into());
    }
    native[..n].copy_from_slice(&bytes[..n]);
    Ok(u64::from_le_bytes(native))
}
