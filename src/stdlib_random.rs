//! Stateless SplitMix64 for repeatable simulations, never for cryptography.
use crate::Result;

fn word(seed: i64, index: u64) -> u64 {
    let mut z =
        (seed as u64).wrapping_add(0x9E3779B97F4A7C15u64.wrapping_mul(index.wrapping_add(1)));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^ (z >> 31)
}

fn index(n: i64) -> Result<u64> {
    u64::try_from(n).map_err(|_| "negative random index".into())
}

pub(super) fn next(seed: i64, n: i64) -> Result<i64> {
    Ok(word(seed, index(n)?) as i64)
}

pub(super) fn unit(seed: i64, n: i64) -> Result<f64> {
    Ok((word(seed, index(n)?) >> 11) as f64 / 9007199254740992.0)
}

pub(super) fn range(seed: i64, n: i64, min: i64, max: i64) -> Result<i64> {
    if min >= max {
        return Err("invalid random range".into());
    }
    let width = (i128::from(max) - i128::from(min)) as u64;
    let start = index(n)?;
    let threshold = width.wrapping_neg() % width;
    // Rejection removes modulo bias. Separate a sample's retry stream from its index.
    let base = word(seed, start) as i64;
    let mut attempt = 0u64;
    loop {
        let v = word(base, attempt);
        if v >= threshold {
            return Ok((i128::from(min) + i128::from(v % width)) as i64);
        }
        // SplitMix64 is a permutation of all 2^64 counters: a valid sample
        // must occur before this counter could overflow.
        attempt = attempt.checked_add(1).ok_or("random counter overflow")?;
    }
}
