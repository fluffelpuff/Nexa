//! Locale-explicit formatting with no clock, locale database or host dependencies.
use crate::Result;

fn locale(s: &str) -> Result<(char, char)> {
    match s {
        "en-US" => Ok((',', '.')),
        "de-DE" => Ok(('.', ',')),
        _ => Err("unsupported formatting locale".into()),
    }
}
fn precision(p: i64) -> Result<usize> {
    if !(0..=18).contains(&p) {
        return Err("format precision limit".into());
    }
    Ok(p as usize)
}
fn grouped(raw: &str, l: &str) -> Result<String> {
    let (group, decimal) = locale(l)?;
    let (sign, raw) = if let Some(s) = raw.strip_prefix('-') {
        ("-", s)
    } else {
        ("", raw)
    };
    let (whole, fraction) = raw.split_once('.').unwrap_or((raw, ""));
    let mut out = sign.to_owned();
    for (i, c) in whole.chars().enumerate() {
        if i != 0 && (whole.len() - i) % 3 == 0 {
            out.push(group);
        }
        out.push(c);
    }
    if !fraction.is_empty() {
        out.push(decimal);
        out.push_str(fraction);
    }
    Ok(out)
}

pub(super) fn number(v: f64, p: i64, l: &str) -> Result<String> {
    let p = precision(p)?;
    if !v.is_finite() {
        return Err("non-finite number".into());
    }
    grouped(&format!("{v:.p$}"), l)
}

// Decimal uses the existing exact fixed-point parser; no float conversion.
// Round ties away from zero at the requested decimal scale.
pub(super) fn decimal(s: &str, p: i64, l: &str) -> Result<String> {
    if !(0..=9).contains(&p) {
        return Err("decimal precision limit".into());
    }
    let n = super::decimal::parse(s)?;
    let unit = 10i128.pow((9 - p) as u32);
    let scaled = (n.abs() + unit / 2) / unit;
    let scale = 10i128.pow(p as u32);
    let sign = if n < 0 && scaled != 0 { "-" } else { "" };
    let raw = if p == 0 {
        format!("{sign}{scaled}")
    } else {
        format!(
            "{sign}{}.{:0width$}",
            scaled / scale,
            scaled % scale,
            width = p as usize
        )
    };
    grouped(&raw, l)
}

pub(super) fn currency(s: &str, code: &str, p: i64, l: &str) -> Result<String> {
    if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err("expected three-letter currency code".into());
    }
    let amount = decimal(s, p, l)?;
    Ok(if l == "de-DE" {
        format!("{amount} {code}")
    } else {
        format!("{code} {amount}")
    })
}

pub(super) fn percent(v: f64, p: i64, l: &str) -> Result<String> {
    Ok(format!("{} %", number(v * 100.0, p, l)?))
}

pub(super) fn byte_size(n: i64, p: i64, l: &str) -> Result<String> {
    if n < 0 {
        return Err("negative byte count".into());
    }
    let units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let mut unit = 0;
    let mut scale = 1u64;
    while unit + 1 < units.len() && n as u64 / scale >= 1024 {
        unit += 1;
        scale *= 1024;
    }
    Ok(format!(
        "{} {}",
        number(n as f64 / scale as f64, p, l)?,
        units[unit]
    ))
}

pub(super) fn duration(sec: i64) -> Result<String> {
    if sec < 0 {
        return Err("negative duration".into());
    }
    Ok(format!(
        "{:02}:{:02}:{:02}",
        sec / 3600,
        (sec / 60) % 60,
        sec % 60
    ))
}

pub(super) fn date(y: i64, m: i64, d: i64, l: &str) -> Result<String> {
    locale(l)?;
    let max = super::time_ops::days_in_month(y, m).map_err(|_| "invalid calendar date")?;
    if !(1..=9999).contains(&y) || !(1..=max).contains(&d) {
        return Err("invalid calendar date".into());
    }
    Ok(if l == "de-DE" {
        format!("{d:02}.{m:02}.{y:04}")
    } else {
        format!("{m:02}/{d:02}/{y:04}")
    })
}

pub(super) fn time(h: i64, m: i64, s: i64) -> Result<String> {
    if !(0..24).contains(&h) || !(0..60).contains(&m) || !(0..60).contains(&s) {
        return Err("invalid clock time".into());
    }
    Ok(format!("{h:02}:{m:02}:{s:02}"))
}

pub(super) fn scientific(v: f64, p: i64, l: &str) -> Result<String> {
    let p = precision(p)?;
    let (_, decimal) = locale(l)?;
    if !v.is_finite() {
        return Err("non-finite number".into());
    }
    Ok(format!("{v:.p$e}").replace('.', &decimal.to_string()))
}
