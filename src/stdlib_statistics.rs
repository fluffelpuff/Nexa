//! Integer samples with floating-point results; intermediate sums remain exact.
use crate::Result;

fn count(values: &[i64]) -> Result<i128> {
    if values.is_empty() {
        return Err("empty statistical sample".into());
    }
    if values.len() > crate::data::MAX_COLLECTION {
        return Err("collection limit".into());
    }
    Ok(values.len() as i128)
}

pub(super) fn mean(values: &[i64]) -> Result<f64> {
    let n = count(values)?;
    let sum: i128 = values.iter().map(|&x| i128::from(x)).sum();
    Ok(sum as f64 / n as f64)
}

pub(super) fn median(mut values: Vec<i64>) -> Result<f64> {
    count(&values)?;
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len() % 2 == 0 {
        Ok((i128::from(values[mid - 1]) + i128::from(values[mid])) as f64 / 2.0)
    } else {
        Ok(values[mid] as f64)
    }
}

pub(super) fn variance(values: &[i64]) -> Result<f64> {
    let n = count(values)?;
    let sum: i128 = values.iter().map(|&x| i128::from(x)).sum();
    // Center in integer space before converting to float: adjacent large i64
    // values must not collapse to the same sample due to float rounding.
    let mut squares = 0.0;
    for &x in values {
        let delta = (i128::from(x) * n - sum) as f64 / n as f64;
        squares += delta * delta;
    }
    Ok(squares / n as f64)
}
