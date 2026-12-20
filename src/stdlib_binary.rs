//! Fixed-width integer encoding, independent of host byte order.
use crate::Result;

pub(super) fn read(raw: &[u8], width: usize, little: bool) -> Result<i64> {
    match width {
        2 => {
            let raw = raw.try_into().map_err(|_| "invalid binary width")?;
            Ok(i64::from(if little {
                u16::from_le_bytes(raw)
            } else {
                u16::from_be_bytes(raw)
            }))
        }
        4 => {
            let raw = raw.try_into().map_err(|_| "invalid binary width")?;
            Ok(i64::from(if little {
                u32::from_le_bytes(raw)
            } else {
                u32::from_be_bytes(raw)
            }))
        }
        8 => {
            let raw = raw.try_into().map_err(|_| "invalid binary width")?;
            Ok(if little {
                i64::from_le_bytes(raw)
            } else {
                i64::from_be_bytes(raw)
            })
        }
        _ => Err("invalid binary width".into()),
    }
}

pub(super) fn write(value: i64, width: usize, little: bool) -> Result<Vec<u8>> {
    // Narrow unsigned conversions must never wrap negative or oversized guest integers.
    match width {
        2 => {
            let value = u16::try_from(value).map_err(|_| "binary integer out of range")?;
            let raw = if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            };
            Ok(raw.to_vec())
        }
        4 => {
            let value = u32::try_from(value).map_err(|_| "binary integer out of range")?;
            let raw = if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            };
            Ok(raw.to_vec())
        }
        8 => {
            let raw = if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            };
            Ok(raw.to_vec())
        }
        _ => Err("invalid binary width".into()),
    }
}

pub(super) fn read_signed(raw: &[u8], width: usize, little: bool) -> Result<i64> {
    match width {
        1 => Ok(i64::from(i8::from_ne_bytes(
            raw.try_into().map_err(|_| "invalid binary width")?,
        ))),
        2 => {
            let b = raw.try_into().map_err(|_| "invalid binary width")?;
            Ok(i64::from(if little {
                i16::from_le_bytes(b)
            } else {
                i16::from_be_bytes(b)
            }))
        }
        4 => {
            let b = raw.try_into().map_err(|_| "invalid binary width")?;
            Ok(i64::from(if little {
                i32::from_le_bytes(b)
            } else {
                i32::from_be_bytes(b)
            }))
        }
        _ => Err("invalid binary width".into()),
    }
}

pub(super) fn write_signed(n: i64, width: usize, little: bool) -> Result<Vec<u8>> {
    match width {
        1 => Ok(i8::try_from(n)
            .map_err(|_| "binary integer out of range")?
            .to_ne_bytes()
            .to_vec()),
        2 => {
            let n = i16::try_from(n).map_err(|_| "binary integer out of range")?;
            Ok(if little {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
            .to_vec())
        }
        4 => {
            let n = i32::try_from(n).map_err(|_| "binary integer out of range")?;
            Ok(if little {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
            .to_vec())
        }
        _ => Err("invalid binary width".into()),
    }
}

pub(super) fn read_float(raw: &[u8], width: usize, little: bool) -> Result<f64> {
    let v = match width {
        4 => {
            let b = raw.try_into().map_err(|_| "invalid binary width")?;
            f64::from(if little {
                f32::from_le_bytes(b)
            } else {
                f32::from_be_bytes(b)
            })
        }
        8 => {
            let b = raw.try_into().map_err(|_| "invalid binary width")?;
            if little {
                f64::from_le_bytes(b)
            } else {
                f64::from_be_bytes(b)
            }
        }
        _ => return Err("invalid binary width".into()),
    };
    if !v.is_finite() {
        return Err("non-finite float".into());
    }
    Ok(v)
}

pub(super) fn write_float(v: f64, width: usize, little: bool) -> Result<Vec<u8>> {
    if !v.is_finite() {
        return Err("non-finite float".into());
    }
    match width {
        4 => {
            let n = v as f32;
            if !n.is_finite() {
                return Err("float32 overflow".into());
            }
            Ok(if little {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
            .to_vec())
        }
        8 => Ok(if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
        .to_vec()),
        _ => Err("invalid binary width".into()),
    }
}
