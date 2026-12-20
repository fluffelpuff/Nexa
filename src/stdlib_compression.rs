//! Memory-only, single-stream compression. No implicit archive extraction.
use crate::Result;
use miniz_oxide::{
    deflate,
    inflate::{
        core::{decompress, inflate_flags, DecompressorOxide},
        TINFLStatus,
    },
};

// Both arguments and results are guest byte slices with u16 counts.
// The requested output bound is checked before invoking either decoder.
pub(super) const MAX_BYTES: usize = crate::data::MAX_COLLECTION;

pub(super) fn compress(raw: &[u8], gzip: bool) -> Result<Vec<u8>> {
    if raw.len() > MAX_BYTES {
        return Err("compression input limit".into());
    }
    let compressed = deflate::compress_to_vec(raw, 1);
    if !gzip {
        if compressed.len() > MAX_BYTES {
            return Err("compression output exceeds byte-slice format".into());
        }
        return Ok(compressed);
    }
    // Fixed timestamp and OS marker make output independent of host and wall clock.
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 4, 255];
    out.extend_from_slice(&compressed);
    out.extend_from_slice(&super::checksum::crc32(raw, false).to_le_bytes());
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    if out.len() > MAX_BYTES {
        return Err("compression output exceeds byte-slice format".into());
    }
    Ok(out)
}

fn inflate(raw: &[u8], limit: usize) -> Result<Vec<u8>> {
    // Allocate one bounded buffer, not the untrusted claimed output size. The extra
    // byte distinguishes an exact-limit stream from a stream that exceeds the limit.
    let mut out = vec![0; limit + 1];
    let (status, used, written) = decompress(
        &mut DecompressorOxide::new(),
        raw,
        &mut out,
        0,
        inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
    );
    if status != TINFLStatus::Done || used != raw.len() || written > limit {
        return Err("invalid, trailing or oversized deflate stream".into());
    }
    out.truncate(written);
    Ok(out)
}

fn word(raw: &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(
        raw.try_into().map_err(|_| "invalid gzip trailer")?,
    ))
}

pub(super) fn decompress_bytes(raw: &[u8], limit: i64, gzip: bool) -> Result<Vec<u8>> {
    if raw.len() > MAX_BYTES || !(0..=MAX_BYTES as i64).contains(&limit) {
        return Err("decompression limit".into());
    }
    if !gzip {
        return inflate(raw, limit as usize);
    }
    if raw.len() < 18 || raw[..3] != [0x1f, 0x8b, 8] || raw[3] & 0xe0 != 0 {
        return Err("invalid gzip header".into());
    }
    let flags = raw[3];
    let end = raw.len() - 8;
    let mut pos = 10;
    if flags & 4 != 0 {
        let length = u16::from_le_bytes(
            raw.get(pos..pos + 2)
                .ok_or("truncated gzip extra")?
                .try_into()
                .map_err(|_| "gzip extra")?,
        ) as usize;
        pos += 2 + length;
        if pos > end {
            return Err("truncated gzip extra".into());
        }
    }
    for flag in [8, 16] {
        if flags & flag != 0 {
            let field = raw.get(pos..end).ok_or("truncated gzip header")?;
            pos += field
                .iter()
                .position(|&b| b == 0)
                .ok_or("unterminated gzip field")?
                + 1;
        }
    }
    if flags & 2 != 0 {
        if pos + 2 > end {
            return Err("truncated gzip header checksum".into());
        }
        let crc = u16::from_le_bytes(
            raw[pos..pos + 2]
                .try_into()
                .map_err(|_| "gzip header checksum")?,
        );
        if super::checksum::crc32(&raw[..pos], false) as u16 != crc {
            return Err("invalid gzip header checksum".into());
        }
        pos += 2;
    }
    let declared = word(&raw[end + 4..])?;
    if declared > limit as u32 {
        return Err("gzip output limit".into());
    }
    let out = inflate(
        raw.get(pos..end).ok_or("truncated gzip stream")?,
        limit as usize,
    )?;
    if out.len() as u32 != declared
        || super::checksum::crc32(&out, false) != word(&raw[end..end + 4])?
    {
        return Err("invalid gzip trailer".into());
    }
    Ok(out)
}

pub(super) fn zstd_compress(raw: &[u8]) -> Result<Vec<u8>> {
    if raw.len() > MAX_BYTES {
        return Err("compression input limit".into());
    }
    let out = ruzstd::encoding::compress_to_vec(raw, ruzstd::encoding::CompressionLevel::Fastest);
    if out.len() > MAX_BYTES {
        return Err("compression output limit".into());
    }
    Ok(out)
}

// Inspect the frame before the backend can allocate its history window.
fn zstd_header(raw: &[u8]) -> Result<(u8, Option<u64>, usize)> {
    if !raw.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        return Err("invalid Zstandard header".into());
    }
    let descriptor = *raw.get(4).ok_or("truncated Zstandard header")?;
    if descriptor & 0x1b != 0 {
        return Err("unsupported Zstandard frame flags".into());
    }
    let single = descriptor & 0x20 != 0;
    let size_flag = descriptor >> 6;
    let size_len = match (size_flag, single) {
        (0, false) => 0,
        (0, true) => 1,
        (1, _) => 2,
        (2, _) => 4,
        _ => 8,
    };
    let start = if single { 5 } else { 6 };
    let size_bytes = raw
        .get(start..start + size_len)
        .ok_or("truncated Zstandard content size")?;
    let declared = if size_len == 0 {
        None
    } else {
        let n = size_bytes
            .iter()
            .enumerate()
            .fold(0u64, |v, (i, &b)| v | (u64::from(b) << (8 * i)));
        Some(if size_len == 2 { n + 256 } else { n })
    };
    let window = if single {
        declared.ok_or("missing Zstandard content size")?
    } else {
        let wd = *raw.get(5).ok_or("truncated Zstandard window")?;
        let base = 1u64 << (10 + (wd >> 3));
        base + (base / 8) * u64::from(wd & 7)
    };
    Ok((
        descriptor,
        declared,
        usize::try_from(window).map_err(|_| "Zstandard window range")?,
    ))
}

pub(super) fn zstd_decompress(raw: &[u8], limit: i64) -> Result<Vec<u8>> {
    use std::io::Read;
    if raw.len() > MAX_BYTES
        || !(0..=MAX_BYTES as i64).contains(&limit)
        || !raw.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
    {
        return Err("invalid or oversized Zstandard frame".into());
    }
    // This profile has no dictionary resolver. Admit only ordinary, dictionary-free frames.
    let (descriptor, declared, window) = zstd_header(raw)?;
    if declared.is_some_and(|n| n > limit as u64) {
        return Err("Zstandard output limit".into());
    }
    let mut source = raw;
    let mut decoder = ruzstd::decoding::StreamingDecoder::new_with_max_window_size(
        &mut source,
        window
            .max(1)
            .try_into()
            .map_err(|_| "Zstandard window range")?,
    )
    .map_err(|_| "invalid Zstandard header")?;
    let mut out = Vec::new();
    decoder
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| "invalid Zstandard stream")?;
    let finished = decoder.decoder.is_finished();
    // The backend exposes the checksum; verify it explicitly before releasing data.
    if descriptor & 0x04 != 0 {
        match (
            decoder.decoder.get_checksum_from_data(),
            decoder.decoder.get_calculated_checksum(),
        ) {
            (Some(expected), Some(actual)) if expected == actual => {}
            _ => return Err("Zstandard checksum mismatch".into()),
        }
    }
    drop(decoder);
    if !finished
        || out.len() > limit as usize
        || !source.is_empty()
        || declared.is_some_and(|n| n != out.len() as u64)
    {
        return Err("invalid, oversized or trailing Zstandard stream".into());
    }
    Ok(out)
}
