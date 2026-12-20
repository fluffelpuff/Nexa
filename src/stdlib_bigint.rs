//! Canonical signed decimal strings at the guest boundary; bounded BigInt internally.
use crate::Result;
use num_bigint::BigInt;
use num_traits::Zero;

// Intentional BigInt1024 datatype profile, not a resource or capacity budget.
const MAX_DIGITS: usize = 1024;
// ceil(log2(10^1024)); final decimal conversion enforces the exact digit limit.
const MAX_BITS: u64 = 3402;

pub(super) fn parse(s: &str) -> Result<BigInt> {
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty() || digits.len() > MAX_DIGITS || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("invalid or oversized integer".into());
    }
    s.parse().map_err(|_| "invalid integer".into())
}

pub(super) fn format(n: BigInt) -> Result<String> {
    if n.bits() > MAX_BITS {
        return Err("integer digit limit".into());
    }
    let s = n.to_str_radix(10);
    if s.trim_start_matches('-').len() > MAX_DIGITS {
        return Err("integer digit limit".into());
    }
    Ok(s)
}

pub(super) fn divide(a: BigInt, b: BigInt, remainder: bool) -> Result<BigInt> {
    if b.is_zero() {
        return Err("integer division by zero".into());
    }
    Ok(if remainder { a % b } else { a / b })
}

pub(super) fn power(mut base: BigInt, exponent: i64) -> Result<BigInt> {
    let mut exp = u64::try_from(exponent).map_err(|_| "integer exponent limit")?;
    let mut result = BigInt::from(1u8);
    // Bound every intermediate before the next multiplication; exponentiation
    // by squaring never allocates a product of more than twice MAX_BITS.
    while exp > 0 {
        if exp & 1 != 0 {
            result *= &base;
            if result.bits() > MAX_BITS {
                return Err("integer power limit".into());
            }
        }
        exp >>= 1;
        if exp > 0 {
            base = &base * &base;
            if base.bits() > MAX_BITS {
                return Err("integer power limit".into());
            }
        }
    }
    Ok(result)
}
