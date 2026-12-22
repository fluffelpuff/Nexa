//! Bounded, memory-only ZIP and USTAR regular-file profiles.
use crate::Result;
use std::collections::{BTreeMap, BTreeSet};

type Files = BTreeMap<String, Vec<u8>>;

// A flat, portable namespace avoids path traversal and ambiguous path normalization.
fn flat_name(raw: &[u8]) -> Result<String> {
    let s = std::str::from_utf8(raw).map_err(|_| "invalid archive name")?;
    if s.is_empty()
        || !s.as_bytes()[0].is_ascii_alphanumeric()
        || s.ends_with('.')
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err("unsupported archive name".into());
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        return Err("reserved archive name".into());
    }
    Ok(s.into())
}

// Tree APIs allow only portable relative paths made of safe individual segments.
fn name(raw: &[u8], tree: bool) -> Result<String> {
    if !tree {
        return flat_name(raw);
    }
    let path = std::str::from_utf8(raw).map_err(|_| "invalid archive name")?;
    for part in path.split('/') {
        flat_name(part.as_bytes())?;
    }
    Ok(path.to_owned())
}

/// The entries of an archive. Names must differ in more than case, and no file may also
/// be the directory of another one.
#[derive(Default)]
struct Entries {
    files: Files,
    names: BTreeSet<String>,
}
impl Entries {
    fn check(&self, name: &str) -> Result<()> {
        let name = name.to_ascii_lowercase();
        let below = format!("{name}/");
        if self.names.contains(&name)
            || name
                .match_indices('/')
                .any(|(i, _)| self.names.contains(&name[..i]))
            || self
                .names
                .range(below.clone()..)
                .next()
                .is_some_and(|other| other.starts_with(&below))
        {
            return Err("duplicate name in archive".into());
        }
        Ok(())
    }

    fn insert(&mut self, name: String, data: Vec<u8>) {
        self.names.insert(name.to_ascii_lowercase());
        self.files.insert(name, data);
    }
}

fn limit(max: i64) -> Result<usize> {
    crate::limits::length(max)
}

fn put(out: &mut Vec<u8>, raw: &[u8]) -> Result<()> {
    crate::limits::admit(out.len().saturating_add(raw.len()), 1)?;
    out.extend_from_slice(raw);
    Ok(())
}

fn take<'a>(raw: &'a [u8], pos: &mut usize, n: usize) -> Result<&'a [u8]> {
    let end = pos.checked_add(n).ok_or("archive length overflow")?;
    let part = raw.get(*pos..end).ok_or("truncated archive")?;
    *pos = end;
    Ok(part)
}

fn u16at(raw: &[u8], pos: usize) -> u16 {
    u16::from_le_bytes([raw[pos], raw[pos + 1]])
}
fn u32at(raw: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes([raw[pos], raw[pos + 1], raw[pos + 2], raw[pos + 3]])
}
fn w16(out: &mut [u8], pos: usize, n: u16) {
    out[pos..pos + 2].copy_from_slice(&n.to_le_bytes());
}
fn w32(out: &mut [u8], pos: usize, n: u32) {
    out[pos..pos + 4].copy_from_slice(&n.to_le_bytes());
}

// Classic ZIP has no larger fields, and its largest values announce ZIP64.
fn zip16(n: usize) -> Result<u16> {
    u16::try_from(n)
        .ok()
        .filter(|n| *n != u16::MAX)
        .ok_or_else(|| "too large for a zip archive".into())
}
fn zip32(n: usize) -> Result<u32> {
    u32::try_from(n)
        .ok()
        .filter(|n| *n != u32::MAX)
        .ok_or_else(|| "too large for a zip archive".into())
}

pub(super) fn zip_encode(files: &Files) -> Result<Vec<u8>> {
    zip_encode_mode(files, false)
}

pub(super) fn zip_encode_mode(files: &Files, compress: bool) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (key, data) in files {
        let crc = super::checksum::crc32(data, false);
        let size = zip32(data.len())?;
        let packed = if compress {
            Some(super::compression::compress(data, false)?)
        } else {
            None
        };
        let compressed = packed.as_ref().filter(|v| v.len() < data.len());
        let payload = compressed.map_or(data.as_slice(), |v| v.as_slice());
        let offset = zip32(out.len())?;
        let mut h = [0; 30];
        w32(&mut h, 0, 0x04034b50);
        w16(&mut h, 4, 20);
        w16(&mut h, 8, if compressed.is_some() { 8 } else { 0 });
        w16(&mut h, 12, 0x21); // 1980-01-01, the earliest DOS date.
        w32(&mut h, 14, crc);
        w32(&mut h, 18, zip32(payload.len())?);
        w32(&mut h, 22, size);
        w16(&mut h, 26, zip16(key.len())?);
        put(&mut out, &h)?;
        put(&mut out, key.as_bytes())?;
        put(&mut out, payload)?;
        let mut c = [0; 46];
        w32(&mut c, 0, 0x02014b50);
        w16(&mut c, 4, 20);
        c[6..32].copy_from_slice(&h[4..30]); // fixed common fields
        w32(&mut c, 42, offset);
        put(&mut central, &c)?;
        put(&mut central, key.as_bytes())?;
    }
    let mut end = [0; 22];
    w32(&mut end, 0, 0x06054b50);
    w16(&mut end, 8, zip16(files.len())?);
    w16(&mut end, 10, zip16(files.len())?);
    w32(&mut end, 12, zip32(central.len())?);
    w32(&mut end, 16, zip32(out.len())?);
    put(&mut out, &central)?;
    put(&mut out, &end)?;
    Ok(out)
}

pub(super) fn zip_decode(raw: &[u8], max: i64) -> Result<Files> {
    zip_decode_mode(raw, max, false)
}

pub(super) fn zip_decode_mode(raw: &[u8], max: i64, tree: bool) -> Result<Files> {
    let mut remaining = limit(max)?;
    let end_pos = raw.len().checked_sub(22).ok_or("truncated zip")?;
    let end = &raw[end_pos..];
    if u32at(end, 0) != 0x06054b50 || u32at(end, 4) != 0 || u16at(end, 20) != 0 {
        return Err("unsupported zip end record".into());
    }
    let count = u16at(end, 10) as usize;
    let start = u32at(end, 16) as usize;
    if u16at(end, 8) as usize != count
        || start.checked_add(u32at(end, 12) as usize) != Some(end_pos)
    {
        return Err("invalid zip directory".into());
    }
    let mut local = 0;
    let mut directory = start;
    let mut files = Entries::default();
    // Require one-to-one, contiguous local and directory records in the same order.
    // This rejects overlap, hidden data and ambiguous duplicate headers.
    for _ in 0..count {
        let c = take(&raw[..end_pos], &mut directory, 46)?;
        let flags = u16at(c, 8);
        let method = u16at(c, 10);
        let mode = (u32at(c, 38) >> 16) & 0xf000;
        if u32at(c, 0) != 0x02014b50
            || flags & !0x800 != 0
            || !matches!(method, 0 | 8)
            || u16at(c, 6) > 20
            || u16at(c, 30) != 0
            || u16at(c, 32) != 0
            || u16at(c, 34) != 0
            || u32at(c, 38) & 0x18 != 0
            || !matches!(mode, 0 | 0x8000)
            || u32at(c, 42) as usize != local
        {
            return Err("unsupported zip entry".into());
        }
        let n = u16at(c, 28) as usize;
        let key = name(take(&raw[..end_pos], &mut directory, n)?, tree)?;
        files.check(&key)?;
        let h = take(&raw[..start], &mut local, 30)?;
        if u32at(h, 0) != 0x04034b50
            || h[4..30] != c[6..32]
            || take(&raw[..start], &mut local, n)? != key.as_bytes()
        {
            return Err("zip local header mismatch".into());
        }
        let size = u32at(c, 24) as usize;
        remaining = remaining.checked_sub(size).ok_or("archive payload limit")?;
        let packed = take(&raw[..start], &mut local, u32at(c, 20) as usize)?;
        let data = if method == 0 {
            if packed.len() != size {
                return Err("zip stored size mismatch".into());
            }
            packed.to_vec()
        } else {
            super::compression::decompress_bytes(packed, size as i64, false)?
        };
        if data.len() != size || super::checksum::crc32(&data, false) != u32at(c, 16) {
            return Err("zip size or checksum mismatch".into());
        }
        files.insert(key, data);
    }
    if local != start || directory != end_pos {
        return Err("trailing zip data".into());
    }
    Ok(files.files)
}

fn octal(raw: &[u8]) -> Result<usize> {
    let mut value = 0u64;
    let mut seen = false;
    let mut ended = false;
    for &b in raw {
        match b {
            b'0'..=b'7' if !ended => {
                seen = true;
                value = value
                    .checked_mul(8)
                    .and_then(|v| v.checked_add(u64::from(b - b'0')))
                    .ok_or("tar number overflow")?;
            }
            b' ' if !seen => {}
            0 | b' ' => ended = true,
            _ => return Err("invalid tar number".into()),
        }
    }
    if !seen {
        return Err("missing tar number".into());
    }
    usize::try_from(value).map_err(|_| "tar number overflow".into())
}
fn field(raw: &[u8]) -> Result<&[u8]> {
    let n = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    if raw[n..].iter().any(|&b| b != 0) {
        return Err("invalid tar text field".into());
    }
    Ok(&raw[..n])
}
fn tar_sum(h: &[u8]) -> usize {
    h.iter()
        .enumerate()
        .map(|(i, &b)| {
            if (148..156).contains(&i) {
                32
            } else {
                usize::from(b)
            }
        })
        .sum()
}
fn write_octal(out: &mut [u8], n: usize) -> Result<()> {
    let digits = format!("{:0width$o}", n, width = out.len() - 1);
    let end = out.len() - 1;
    if digits.len() > end {
        return Err("too large for a tar archive".into());
    }
    out[..end].copy_from_slice(digits.as_bytes());
    Ok(())
}

pub(super) fn tar_encode(files: &Files) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for (key, data) in files {
        // USTAR stores up to 100 name bytes and an optional 155-byte path prefix.
        let (prefix, name) = if key.len() <= 100 {
            ("", key.as_str())
        } else {
            let split = key
                .rmatch_indices('/')
                .find(|(i, _)| *i <= 155 && key.len() - *i - 1 <= 100)
                .map(|(i, _)| i)
                .ok_or("USTAR path field limit")?;
            (&key[..split], &key[split + 1..])
        };
        let mut h = [0; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
        write_octal(&mut h[100..108], 0o644)?;
        write_octal(&mut h[108..116], 0)?;
        write_octal(&mut h[116..124], 0)?;
        write_octal(&mut h[124..136], data.len())?;
        write_octal(&mut h[136..148], 0)?;
        h[156] = b'0';
        h[257..265].copy_from_slice(b"ustar\x0000");
        let sum = tar_sum(&h);
        write_octal(&mut h[148..155], sum)?;
        h[155] = b' ';
        put(&mut out, &h)?;
        put(&mut out, data)?;
        put(&mut out, &[0; 512][..(512 - data.len() % 512) % 512])?;
    }
    put(&mut out, &[0; 1024])?;
    Ok(out)
}

pub(super) fn tar_decode(raw: &[u8], max: i64) -> Result<Files> {
    tar_decode_mode(raw, max, false)
}

pub(super) fn tar_decode_mode(raw: &[u8], max: i64, tree: bool) -> Result<Files> {
    let mut remaining = limit(max)?;
    if raw.len() % 512 != 0 {
        return Err("invalid tar block length".into());
    }
    let mut pos = 0;
    let mut files = Entries::default();
    loop {
        let h = take(raw, &mut pos, 512)?;
        if h.iter().all(|&b| b == 0) {
            if raw.len() - pos < 512 || raw[pos..].iter().any(|&b| b != 0) {
                return Err("invalid tar end blocks".into());
            }
            return Ok(files.files);
        }
        if &h[257..265] != b"ustar\x0000"
            || !matches!(h[156], 0 | b'0')
            || h[157..257].iter().any(|&b| b != 0)
            || octal(&h[148..156])? != tar_sum(h)
        {
            return Err("unsupported tar entry or invalid checksum".into());
        }
        let leaf = field(&h[..100])?;
        let prefix = field(&h[345..500])?;
        if leaf.is_empty() {
            return Err("missing USTAR name".into());
        }
        let mut raw_name = prefix.to_vec();
        if !prefix.is_empty() {
            raw_name.push(b'/');
        }
        raw_name.extend_from_slice(leaf);
        let key = name(&raw_name, tree)?;
        files.check(&key)?;
        let n = octal(&h[124..136])?;
        remaining = remaining.checked_sub(n).ok_or("archive payload limit")?;
        let data = take(raw, &mut pos, n)?.to_vec();
        if take(raw, &mut pos, (512 - n % 512) % 512)?
            .iter()
            .any(|&b| b != 0)
        {
            return Err("nonzero tar padding".into());
        }
        files.insert(key, data);
    }
}

pub(super) fn from_value(v: &crate::Value) -> Result<Files> {
    from_value_mode(v, false)
}

pub(super) fn from_value_mode(v: &crate::Value, tree: bool) -> Result<Files> {
    let crate::Value::Map(_, entries) = v else {
        return Err("expected archive map".into());
    };
    let mut files = Entries::default();
    for (k, v) in entries.iter() {
        let key = name(super::text(k)?.as_bytes(), tree)?;
        files.check(&key)?;
        files.insert(key, super::byte_values(v)?);
    }
    Ok(files.files)
}

pub(super) fn to_value(files: Files) -> Result<crate::Value> {
    let mut values = Vec::new();
    for (name, data) in files {
        values.push(crate::Value::text(&name)?);
        values.push(super::bytes(&data)?);
    }
    crate::Value::make(super::archive_map(), values)
}
