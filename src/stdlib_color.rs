//! Normalized sRGB/RGBA and HSL (degrees, normalized saturation/lightness).
use crate::Result;

pub(super) fn channels(v: &[f64], n: usize) -> Result<()> {
    if v.len() != n || v.iter().any(|x| !(0.0..=1.0).contains(x)) {
        return Err("invalid color channels".into());
    }
    Ok(())
}

pub(super) fn parse_hex(s: &str) -> Result<Vec<f64>> {
    let s = s.strip_prefix('#').ok_or("expected #HEX color")?;
    if !matches!(s.len(), 3 | 4 | 6 | 8) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid HEX color".into());
    }
    let mut out = Vec::with_capacity(4);
    if s.len() <= 4 {
        for c in s.chars() {
            out.push(f64::from(c.to_digit(16).ok_or("invalid HEX color")?) / 15.0);
        }
    } else {
        for i in (0..s.len()).step_by(2) {
            out.push(
                f64::from(u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| "invalid HEX color")?)
                    / 255.0,
            );
        }
    }
    if out.len() == 3 {
        out.push(1.0);
    }
    Ok(out)
}

pub(super) fn hex(v: &[f64]) -> Result<String> {
    if !matches!(v.len(), 3 | 4) {
        return Err("expected RGB or RGBA".into());
    }
    channels(v, v.len())?;
    let mut s = String::from("#");
    for &x in v {
        s.push_str(&format!("{:02X}", (x * 255.0).round() as u8));
    }
    Ok(s)
}

pub(super) fn to_hsl(v: &[f64]) -> Result<Vec<f64>> {
    channels(v, 3)?;
    let (r, g, b) = (v[0], v[1], v[2]);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let l = (max + min) / 2.0;
    if d == 0.0 {
        return Ok(vec![0.0, 0.0, l]);
    }
    let h = if max == r {
        (g - b) / d
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let denom = if l <= 0.5 {
        max + min
    } else {
        (1.0 - max) + (1.0 - min)
    };
    Ok(vec![
        (h * 60.0).rem_euclid(360.0),
        (d / denom).clamp(0.0, 1.0),
        l,
    ])
}

pub(super) fn from_hsl(v: &[f64]) -> Result<Vec<f64>> {
    if v.len() != 3 || !(0.0..=360.0).contains(&v[0]) {
        return Err("invalid HSL".into());
    }
    channels(&v[1..], 2)?;
    let (h, s, l) = (v[0].rem_euclid(360.0) / 60.0, v[1], v[2]);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let rgb = match h as u32 {
        0 => [c, x, 0.0],
        1 => [x, c, 0.0],
        2 => [0.0, c, x],
        3 => [0.0, x, c],
        4 => [x, 0.0, c],
        _ => [c, 0.0, x],
    };
    Ok(rgb
        .iter()
        .map(|z| (z + l - c / 2.0).clamp(0.0, 1.0))
        .collect())
}

pub(super) fn interpolate(a: &[f64], b: &[f64], t: f64) -> Result<Vec<f64>> {
    if !matches!(a.len(), 3 | 4) || !(0.0..=1.0).contains(&t) {
        return Err("invalid interpolation".into());
    }
    channels(a, a.len())?;
    channels(b, a.len())?;
    Ok(a.iter()
        .zip(b)
        .map(|(&x, &y)| (x + (y - x) * t).clamp(0.0, 1.0))
        .collect())
}

pub(super) fn contrast(a: &[f64], b: &[f64]) -> Result<f64> {
    channels(a, 3)?;
    channels(b, 3)?;
    fn luminance(v: &[f64]) -> f64 {
        let lin = |x: f64| {
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(v[0]) + 0.7152 * lin(v[1]) + 0.0722 * lin(v[2])
    }
    let (x, y) = (luminance(a), luminance(b));
    Ok((x.max(y) + 0.05) / (x.min(y) + 0.05))
}
