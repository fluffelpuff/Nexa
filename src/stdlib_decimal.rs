//! Exact fixed-point decimal arithmetic, without binary floating-point conversions.
use crate::Result;

const SCALE: i128 = 1_000_000_000;
const MAX: i128 = SCALE * SCALE - 1;

fn bounded(n: i128) -> Result<i128> {
    if !(-MAX..=MAX).contains(&n) {
        Err("decimal range exceeded".into())
    } else {
        Ok(n)
    }
}

pub(super) fn parse(text: &str) -> Result<i128> {
    let (negative, text) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = match text.split_once('.') {
        Some((w, f)) if !f.is_empty() => (w, f),
        Some(_) => return Err("invalid decimal".into()),
        None => (text, ""),
    };
    if whole.is_empty()
        || whole.len() > 9
        || fraction.len() > 9
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err("invalid decimal".into());
    }
    let integer = whole.parse::<i128>().map_err(|_| "invalid decimal")?;
    let mut frac = 0i128;
    for b in fraction.bytes() {
        frac = frac * 10 + i128::from(b - b'0');
    }
    let n = integer * SCALE + frac * 10i128.pow((9 - fraction.len()) as u32);
    bounded(if negative { -n } else { n })
}

pub(super) fn format(n: i128) -> Result<String> {
    let n = bounded(n)?;
    let sign = if n < 0 { "-" } else { "" };
    let n = n.abs();
    let whole = n / SCALE;
    let fraction = n % SCALE;
    if fraction == 0 {
        return Ok(format!("{sign}{whole}"));
    }
    let fraction = format!("{fraction:09}");
    Ok(format!("{sign}{whole}.{}", fraction.trim_end_matches('0')))
}

pub(super) fn multiply(a: i128, b: i128) -> Result<i128> {
    // Parsed coefficients are at most 18 digits, so their product fits in i128.
    let product = a * b;
    if product % SCALE != 0 {
        return Err("inexact decimal result".into());
    }
    bounded(product / SCALE)
}

pub(super) fn divide(a: i128, b: i128) -> Result<i128> {
    if b == 0 {
        return Err("decimal division by zero".into());
    }
    let numerator = a * SCALE;
    if numerator % b != 0 {
        return Err("inexact decimal result".into());
    }
    bounded(numerator / b)
}
