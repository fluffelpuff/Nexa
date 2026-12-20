//! Gregorian calendar arithmetic on explicit UTC timestamps (seconds, no leap seconds).
use crate::Result;

pub(super) fn days_in_month(y: i64, m: i64) -> Result<i64> {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Ok(31),
        4 | 6 | 9 | 11 => Ok(30),
        2 => Ok(if super::leap(y) { 29 } else { 28 }),
        _ => Err("invalid month".into()),
    }
}

// A March-based Gregorian year makes leap days fall at the end of each cycle.
fn days(y: i64, m: i64, d: i64) -> Result<i64> {
    if !(1..=9999).contains(&y) || !(1..=days_in_month(y, m)?).contains(&d) {
        return Err("invalid calendar date".into());
    }
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let year = y.rem_euclid(400);
    let month = if m > 2 { m - 3 } else { m + 9 };
    Ok(era * 146097 + year * 365 + year / 4 - year / 100 + (153 * month + 2) / 5 + d - 1 - 719468)
}

pub(super) fn timestamp(y: i64, m: i64, d: i64, h: i64, min: i64, s: i64) -> Result<i64> {
    if !(0..24).contains(&h) || !(0..60).contains(&min) || !(0..60).contains(&s) {
        return Err("invalid clock time".into());
    }
    Ok(days(y, m, d)? * 86400 + h * 3600 + min * 60 + s)
}

pub(super) fn parts(t: i64) -> Result<[i64; 6]> {
    if !(-62135596800..=253402300799).contains(&t) {
        return Err("timestamp range".into());
    }
    let z = t.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let sec = t.rem_euclid(86400);
    Ok([y, m, d, sec / 3600, sec / 60 % 60, sec % 60])
}

pub(super) fn parse(s: &str) -> Result<i64> {
    let b = s.as_bytes();
    if !matches!(b.len(), 20 | 25)
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return Err("expected ISO 8601 date-time with Z or numeric offset".into());
    }
    let n = |start: usize, end: usize| -> Result<i64> {
        let field = &b[start..end];
        if !field.iter().all(u8::is_ascii_digit) {
            return Err("invalid date digit".into());
        }
        Ok(field.iter().fold(0, |v, c| v * 10 + i64::from(*c - b'0')))
    };
    let t = timestamp(
        n(0, 4)?,
        n(5, 7)?,
        n(8, 10)?,
        n(11, 13)?,
        n(14, 16)?,
        n(17, 19)?,
    )?;
    if b.len() == 20 && b[19] == b'Z' {
        return Ok(t);
    }
    if b.len() != 25 || !matches!(b[19], b'+' | b'-') || b[22] != b':' {
        return Err("invalid UTC offset".into());
    }
    let h = n(20, 22)?;
    let m = n(23, 25)?;
    if h > 23 || m > 59 || (b[19] == b'-' && h == 0 && m == 0) {
        return Err("invalid or unknown UTC offset".into());
    }
    let delta = h * 3600 + m * 60;
    add(t, if b[19] == b'+' { -delta } else { delta })
}

pub(super) fn format(t: i64) -> Result<String> {
    let [y, m, d, h, min, s] = parts(t)?;
    Ok(format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}Z"))
}

pub(super) fn add(t: i64, delta: i64) -> Result<i64> {
    parts(t)?;
    let out = t.checked_add(delta).ok_or("timestamp overflow")?;
    parts(out)?;
    Ok(out)
}

pub(super) fn difference(a: i64, b: i64) -> Result<i64> {
    parts(a)?;
    parts(b)?;
    Ok(a - b)
}

pub(super) fn weekday(t: i64) -> Result<i64> {
    parts(t)?;
    Ok((t.div_euclid(86400) + 3).rem_euclid(7) + 1)
}

pub(super) fn add_days(t: i64, n: i64) -> Result<i64> {
    add(t, n.checked_mul(86400).ok_or("timestamp overflow")?)
}

pub(super) fn day_of_year(t: i64) -> Result<i64> {
    let [y, m, d, _, _, _] = parts(t)?;
    Ok(days(y, m, d)? - days(y, 1, 1)? + 1)
}
