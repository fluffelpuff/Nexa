//! Two-dimensional Cartesian geometry using finite Float64 values. Rectangles are [x,y,width,height].
use crate::Result;
fn finite(value: f64) -> Result<f64> {
    if !value.is_finite() {
        return Err("non-finite geometry result".into());
    }
    Ok(value)
}

pub(super) fn point(v: &[f64]) -> Result<[f64; 2]> {
    if v.len() != 2 || v.iter().any(|x| !x.is_finite()) {
        return Err("invalid point/vector".into());
    }
    Ok([v[0], v[1]])
}

fn rect(v: &[f64]) -> Result<[f64; 4]> {
    if v.len() != 4 || v.iter().any(|x| !x.is_finite()) || v[2] < 0.0 || v[3] < 0.0 {
        return Err("invalid rectangle".into());
    }
    let (right, bottom) = (v[0] + v[2], v[1] + v[3]);
    finite(right)?;
    finite(bottom)?;
    Ok([v[0], v[1], right, bottom])
}

fn norm(x: f64, y: f64) -> f64 {
    let m = x.abs().max(y.abs());
    if m == 0.0 {
        return 0.0;
    }
    let (x, y) = (x / m, y / m);
    m * (x * x + y * y).sqrt()
}

pub(super) fn distance(a: &[f64], b: &[f64]) -> Result<f64> {
    let (a, b) = (point(a)?, point(b)?);
    finite(norm(a[0] - b[0], a[1] - b[1]))
}
pub(super) fn dot(a: &[f64], b: &[f64]) -> Result<f64> {
    let (a, b) = (point(a)?, point(b)?);
    finite(a[0] * b[0] + a[1] * b[1])
}
pub(super) fn cross(a: &[f64], b: &[f64]) -> Result<f64> {
    let (a, b) = (point(a)?, point(b)?);
    finite(a[0] * b[1] - a[1] * b[0])
}
pub(super) fn add(a: &[f64], b: &[f64], subtract: bool) -> Result<Vec<f64>> {
    let (a, b) = (point(a)?, point(b)?);
    let sign = if subtract { -1.0 } else { 1.0 };
    Ok(point(&[a[0] + sign * b[0], a[1] + sign * b[1]])?.to_vec())
}
pub(super) fn scale(a: &[f64], factor: f64) -> Result<Vec<f64>> {
    let a = point(a)?;
    Ok(point(&[a[0] * factor, a[1] * factor])?.to_vec())
}
pub(super) fn normalize(a: &[f64]) -> Result<Vec<f64>> {
    let a = point(a)?;
    let m = a[0].abs().max(a[1].abs());
    if m == 0.0 {
        return Err("zero vector".into());
    }
    let (x, y) = (a[0] / m, a[1] / m);
    let len = norm(x, y);
    Ok(vec![x / len, y / len])
}
pub(super) fn contains(r: &[f64], p: &[f64]) -> Result<bool> {
    let (r, p) = (rect(r)?, point(p)?);
    Ok(p[0] >= r[0] && p[0] <= r[2] && p[1] >= r[1] && p[1] <= r[3])
}
pub(super) fn intersection(a: &[f64], b: &[f64]) -> Result<Vec<f64>> {
    let (a, b) = (rect(a)?, rect(b)?);
    let (x, y, r, d) = (
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    );
    // Touching edges count as collision, and yield a zero-area intersection.
    if r < x || d < y {
        Ok(vec![])
    } else {
        Ok(vec![x, y, finite(r - x)?, finite(d - y)?])
    }
}
