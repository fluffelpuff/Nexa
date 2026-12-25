//! Shared aggregate instruction signatures. The verifier applies these to types;
//! execution uses the same operation definitions on immutable values.
use crate::*;

/// Removes and returns the top `Type` from `s` (`&mut Vec<Type>`).
///
/// # Errors
///
/// Returns an error if the verification stack is empty.
fn pop(s: &mut Vec<Type>) -> Result<Type> {
    s.pop().ok_or("aggregate stack underflow".into())
}

/// Consumes the top type from `s` (`&mut Vec<Type>`) and compares it with
/// `t` (`&Type`), returning `Ok(())` when they match.
///
/// # Errors
///
/// Returns an error on stack underflow or type mismatch. The operand is
/// already removed when its type does not match.
fn expect(s: &mut Vec<Type>, t: &Type) -> Result<()> {
    if &pop(s)? != t {
        Err("aggregate operand type mismatch".into())
    } else {
        Ok(())
    }
}

/// Verifies an aggregate or conversion instruction against the type stack.
///
/// `op` (`&Op`) is the instruction under verification.
/// `s` (`&mut Vec<Type>`) is the abstract operand stack to update.
/// Returns `Ok(true)` when handled, or `Ok(false)` for other instructions.
///
/// # Errors
///
/// Returns an error on invalid types, arity, indices, limits, or stack
/// underflow. A handled instruction may consume operands before failing.
pub fn check(op: &Op, s: &mut Vec<Type>) -> Result<bool> {
    use Op::*;
    let t = match op {
        Convert(t) => {
            if matches!(t, Type::Enum(..)) {
                t.validate()?;
            }
            let from = pop(s)?;
            if !can_convert(&from, t) {
                return Err("invalid numeric conversion".into());
            }
            t.clone()
        }
        RangeKey | RangeValue => {
            expect(s, &Type::Int)?;
            match pop(s)? {
                Type::Array(_, e) | Type::Slice(e) => {
                    if matches!(op, RangeKey) {
                        Type::Int
                    } else {
                        (*e).clone()
                    }
                }
                Type::Map(k, v) => {
                    if matches!(op, RangeKey) {
                        (*k).clone()
                    } else {
                        (*v).clone()
                    }
                }
                _ => return Err("range requires collection".into()),
            }
        }
        Make(t, n) => {
            t.validate()?;
            let n = crate::limits::position(*n);
            match t {
                Type::Array(len, e) => {
                    if n != crate::limits::position(*len) {
                        return Err("array constructor arity".into());
                    }
                    for _ in 0..n {
                        expect(s, e)?;
                    }
                }
                Type::Slice(e) => {
                    for _ in 0..n {
                        expect(s, e)?;
                    }
                }
                Type::Map(k, v) => {
                    if n % 2 != 0 {
                        return Err("map constructor arity".into());
                    }
                    for _ in 0..n / 2 {
                        expect(s, v)?;
                        expect(s, k)?;
                    }
                }
                Type::Tuple(ts) => {
                    if n != ts.len() {
                        return Err("tuple arity".into());
                    }
                    for t in ts.iter().rev() {
                        expect(s, t)?;
                    }
                }
                Type::Struct(_, f) => {
                    if n != f.len() {
                        return Err("struct constructor arity".into());
                    }
                    for (_, t) in f.iter().rev() {
                        expect(s, t)?;
                    }
                }
                Type::Optional(e) => {
                    if n > 1 {
                        return Err("optional constructor arity".into());
                    }
                    if n == 1 {
                        expect(s, e)?;
                    }
                }
                _ => return Err("not an aggregate type".into()),
            }
            t.clone()
        }
        ErrorNew => {
            expect(s, &Type::String)?;
            Type::Error
        }
        ErrorMessage => {
            expect(s, &Type::Error)?;
            Type::String
        }
        Field(i) => pop(s)?.field(*i)?,
        SetField(i) => {
            let v = pop(s)?;
            let t = pop(s)?;
            if !matches!(&t, Type::Struct(..)) || t.field(*i)? != v {
                return Err("field type mismatch".into());
            }
            t
        }
        Index => {
            let k = pop(s)?;
            let t = pop(s)?;
            match t {
                Type::Map(key, v) if *key == k => Type::Optional(v),
                Type::Array(_, e) | Type::Slice(e) if k == Type::Int => (*e).clone(),
                _ => return Err("invalid index".into()),
            }
        }
        Len => {
            if !matches!(pop(s)?, Type::Array(..) | Type::Slice(_) | Type::Map(..)) {
                return Err("expected collection".into());
            }
            Type::Int
        }
        Append => {
            let v = pop(s)?;
            let t = pop(s)?;
            if !matches!(&t, Type::Slice(e) if **e == v) {
                return Err("append requires matching slice element".into());
            }
            t
        }
        TakeIndex => {
            let k = pop(s)?;
            let t = pop(s)?;
            let (Type::Array(_, e) | Type::Slice(e)) = &t else {
                return Err("expected array or slice".into());
            };
            if k != Type::Int {
                return Err("invalid index".into());
            }
            let e = (**e).clone();
            s.push(t);
            s.push(k);
            e
        }
        SetIndex => {
            let v = pop(s)?;
            let k = pop(s)?;
            let t = pop(s)?;
            match &t {
                Type::Array(_, e) | Type::Slice(e) if k == Type::Int && **e == v => {}
                Type::Map(key, e) if **key == k && **e == v => {}
                _ => return Err("invalid collection update".into()),
            }
            t
        }
        RemoveKey => {
            let k = pop(s)?;
            let t = pop(s)?;
            if !matches!(&t, Type::Map(key, _) if **key == k) {
                return Err("invalid map removal".into());
            }
            t
        }
        IsSome => {
            if !matches!(pop(s)?, Type::Optional(_)) {
                return Err("expected optional".into());
            }
            Type::Bool
        }
        UnwrapOr => {
            let v = pop(s)?;
            let t = pop(s)?;
            if !matches!(t, Type::Optional(e) if *e == v) {
                return Err("optional fallback type".into());
            }
            v
        }
        Unwrap => {
            let Type::Optional(t) = pop(s)? else {
                return Err("expected optional".into());
            };
            (*t).clone()
        }
        Slice => {
            expect(s, &Type::Int)?;
            expect(s, &Type::Int)?;
            Type::Slice(std::sync::Arc::new(pop(s)?.element()?))
        }
        _ => return Ok(false),
    };
    s.push(t);
    Ok(true)
}

/// Removes and returns the top `Value` from `s` (`&mut Vec<Value>`).
///
/// # Errors
///
/// Returns an error if the operand stack is empty.
fn val(s: &mut Vec<Value>) -> Result<Value> {
    s.pop().ok_or("aggregate stack underflow".into())
}

/// Consumes the top value from `s` (`&mut Vec<Value>`) as a collection index.
/// Returns a nonnegative `usize` on success.
///
/// # Errors
///
/// Rejects stack underflow, non-integer values, and indices outside the
/// platform `usize` range. The operand is consumed before validation.
fn index(s: &mut Vec<Value>) -> Result<usize> {
    let Value::Int(n) = val(s)? else {
        return Err("expected integer index".into());
    };
    usize::try_from(n).map_err(|_| "index out of range".into())
}

/// Executes an aggregate or conversion instruction on the value stack.
///
/// `op` (`&Op`) identifies the operation.
/// `s` (`&mut Vec<Value>`) is the runtime operand stack to update.
/// Returns `Ok(true)` after pushing a validated result, or `Ok(false)` for
/// unsupported instructions.
///
/// # Errors
///
/// Returns an error for invalid operands, bounds, resource limits, or stack
/// underflow. Operands may be consumed before an error is returned.
pub fn execute(op: &Op, s: &mut Vec<Value>) -> Result<bool> {
    execute_with_storage_budget(op, s, &mut { usize::MAX })
}

pub(crate) fn execute_with_storage_budget(
    op: &Op,
    s: &mut Vec<Value>,
    remaining: &mut usize,
) -> Result<bool> {
    use Op::*;
    let v = match op {
        Convert(t) => convert(val(s)?, t)?,
        RangeKey | RangeValue => {
            let i = index(s)?;
            match val(s)? {
                Value::Sequence(_, a) => {
                    let v = a.get(i).ok_or("range index")?;
                    if matches!(op, RangeKey) {
                        Value::Int(i as i64)
                    } else {
                        v.clone()
                    }
                }
                #[cfg(not(feature = "without-map"))]
                Value::Map(_, a) => {
                    let (k, v) = a.get(i).ok_or("range index")?;
                    if matches!(op, RangeKey) {
                        k.clone()
                    } else {
                        v.clone()
                    }
                }
                _ => return Err("range requires collection".into()),
            }
        }
        Make(t, n) => {
            let at = s
                .len()
                .checked_sub(*n as usize)
                .ok_or("constructor stack")?;
            let values = s.split_off(at);
            if matches!(t, Type::Struct(..)) {
                let value = Value::record_with_storage_budget(t.clone(), values, remaining)?;
                value.validate()?;
                value
            } else {
                Value::make(t.clone(), values)?
            }
        }
        #[cfg(not(feature = "without-error"))]
        ErrorNew => {
            let Value::String(s) = val(s)? else {
                return Err("expected error message".into());
            };
            Value::Error(Some(s))
        }
        #[cfg(not(feature = "without-error"))]
        ErrorMessage => {
            let Value::Error(e) = val(s)? else {
                return Err("expected error".into());
            };
            Value::String(e.unwrap_or_else(|| "".into()))
        }
        Field(i) => match val(s)? {
            Value::Record(_, storage) => {
                storage.field_with_storage_budget(*i as usize, remaining)?
            }
            Value::Tuple(_, a) => a.get(*i as usize).cloned().ok_or("field index")?,
            _ => return Err("expected record or tuple".into()),
        },
        #[cfg(feature = "without-struct")]
        SetField(_) => return Err("feature disabled by VM profile: struct".into()),
        #[cfg(not(feature = "without-struct"))]
        SetField(i) => {
            let v = val(s)?;
            let Value::Record(t, a) = val(s)? else {
                return Err("expected struct".into());
            };
            let mut a = a.fields_with_storage_budget(remaining)?;
            *a.get_mut(*i as usize).ok_or("field index")? = v;
            Value::record_with_storage_budget(t, a, remaining)?
        }
        Index => {
            let k = val(s)?;
            val(s)?.index(&k)?
        }
        Len => Value::Int(val(s)?.len()?),
        #[cfg(not(feature = "without-slice"))]
        Append => {
            let v = val(s)?;
            let result = val(s)?.push(v)?;
            s.push(result);
            return Ok(true);
        }
        SetIndex => {
            let v = val(s)?;
            let k = val(s)?;
            let result = val(s)?.set(k, v)?;
            s.push(result);
            return Ok(true);
        }
        #[cfg(any(not(feature = "without-array"), not(feature = "without-slice")))]
        TakeIndex => {
            let k = val(s)?;
            let (collection, member) = val(s)?.take(&k)?;
            s.push(collection);
            s.push(k);
            s.push(member);
            return Ok(true);
        }
        #[cfg(not(feature = "without-map"))]
        RemoveKey => {
            let k = val(s)?;
            let Value::Map(t, a) = val(s)? else {
                return Err("expected map".into());
            };
            Value::Map(
                t,
                a.iter()
                    .filter(|(x, _)| x != &k)
                    .cloned()
                    .collect::<Vec<_>>()
                    .into(),
            )
        }
        #[cfg(not(feature = "without-optional"))]
        IsSome => {
            let Value::Optional(_, v) = val(s)? else {
                return Err("expected optional".into());
            };
            Value::Bool(v.is_some())
        }
        #[cfg(not(feature = "without-optional"))]
        UnwrapOr => {
            let fallback = val(s)?;
            let Value::Optional(_, v) = val(s)? else {
                return Err("expected optional".into());
            };
            v.map(|v| (*v).clone()).unwrap_or(fallback)
        }
        #[cfg(not(feature = "without-optional"))]
        Unwrap => {
            let Value::Optional(_, Some(v)) = val(s)? else {
                return Err("optional has no value".into());
            };
            (*v).clone()
        }
        #[cfg(not(feature = "without-slice"))]
        Slice => {
            let end = index(s)?;
            let start = index(s)?;
            let Value::Sequence(t, a) = val(s)? else {
                return Err("expected sequence".into());
            };
            Value::Sequence(
                Type::Slice(std::sync::Arc::new(t.element()?)),
                a.get(start..end).ok_or("slice bounds")?.to_vec().into(),
            )
        }
        _ => return Ok(false),
    };
    v.validate()?;
    s.push(v);
    Ok(true)
}

/// Numeric conversions never wrap, and float64 is finite with canonical zero.
///
/// Returns whether `t` (`&Type`) is an integer, byte, or float64 type.
pub fn numeric(t: &Type) -> bool {
    matches!(t, Type::Int | Type::Byte | Type::Float64 | Type::Float(_))
}

/// Enum conversion is explicit and restricted to existing integer types.
pub fn can_convert(from: &Type, to: &Type) -> bool {
    (numeric(from) && numeric(to))
        || (from == to && matches!(from, Type::Enum(..)))
        || matches!(
            (from, to),
            (Type::Enum(..), Type::Int | Type::Byte) | (Type::Int | Type::Byte, Type::Enum(..))
        )
}

/// Converts a value between supported numeric types without wrapping.
///
/// `v` (`Value`) is the input value; `t` (`&Type`) is the target type.
/// Returns the converted `Value`, or the original value for an identical type.
/// Float-to-integer conversions truncate fractional parts toward zero.
///
/// # Errors
///
/// Rejects unsupported conversions and out-of-range numeric values.
pub fn convert(v: Value, t: &Type) -> Result<Value> {
    // Validate enum membership even when the value comes from a host caller.
    if matches!(&v, Value::Enum(..)) {
        v.validate()?;
    }
    // Preserve the exact representation when no conversion is required.
    if &v.ty() == t {
        return Ok(v);
    }
    if matches!(v, Value::Float(..)) || matches!(t, Type::Float(_)) {
        return crate::float::convert(v, t);
    }
    match (v, t) {
        #[cfg(all(not(feature = "without-enum"), not(feature = "without-int")))]
        (Value::Int(n), Type::Enum(..)) => Value::enum_value(t.clone(), n),
        #[cfg(all(not(feature = "without-enum"), not(feature = "without-byte")))]
        (Value::Byte(n), Type::Enum(..)) => Value::enum_value(t.clone(), i64::from(n)),
        #[cfg(all(not(feature = "without-enum"), not(feature = "without-int")))]
        (Value::Enum(_, n), Type::Int) => Ok(Value::Int(n)),
        #[cfg(all(not(feature = "without-enum"), not(feature = "without-byte")))]
        (Value::Enum(_, n), Type::Byte) => u8::try_from(n)
            .map(Value::Byte)
            .map_err(|_| "byte out of range".into()),
        #[cfg(all(not(feature = "without-int"), not(feature = "without-byte")))]
        (Value::Int(n), Type::Byte) => u8::try_from(n)
            .map(Value::Byte)
            .map_err(|_| "byte out of range".into()),
        #[cfg(all(not(feature = "without-int"), not(feature = "without-byte")))]
        (Value::Byte(n), Type::Int) => Ok(Value::Int(n as i64)),
        #[cfg(all(not(feature = "without-int"), not(feature = "without-float64")))]
        (Value::Int(n), Type::Float64) => Value::float(n as f64),
        #[cfg(all(not(feature = "without-byte"), not(feature = "without-float64")))]
        (Value::Byte(n), Type::Float64) => Value::float(n as f64),
        #[cfg(all(not(feature = "without-float64"), not(feature = "without-int")))]
        (Value::Float64(bits), Type::Int) => {
            let n = f64::from_bits(bits);
            if (-9223372036854775808.0..9223372036854775808.0).contains(&n) {
                Ok(Value::Int(n as i64))
            } else {
                Err("int out of range".into())
            }
        }
        #[cfg(all(not(feature = "without-float64"), not(feature = "without-byte")))]
        (Value::Float64(bits), Type::Byte) => {
            let n = f64::from_bits(bits);
            if (0.0..256.0).contains(&n) {
                Ok(Value::Byte(n as u8))
            } else {
                Err("byte out of range".into())
            }
        }
        _ => Err("invalid numeric conversion".into()),
    }
}

/// Evaluates a binary arithmetic or ordering operation.
///
/// `op` (`&Op`) selects the operation; `a` and `b` (`Value`) are the left
/// and right operands. Returns a numeric result or a boolean comparison.
///
/// # Errors
///
/// Rejects mismatched operands, unsupported operations, overflow, zero
/// divisors, and non-finite floating-point results.
pub fn numeric_binary(op: &Op, a: Value, b: Value) -> Result<Value> {
    use Op::*;
    let ty = match op {
        Add(t) | Sub(t) | Mul(t) | Div(t) | Rem(t) | Lt(t) | Le(t) => t,
        _ => return Err("invalid numeric operation".into()),
    };
    match (ty, a, b) {
        (Type::Float(w), Value::Float(a_width, a), Value::Float(b_width, b))
            if *w == a_width && *w == b_width =>
        {
            crate::float::binary(op, *w, &a, &b)
        }
        #[cfg(not(feature = "without-int"))]
        (Type::Int, Value::Int(a), Value::Int(b)) => {
            if matches!(op, Lt(_) | Le(_)) {
                return Ok(Value::Bool(if matches!(op, Lt(_)) {
                    a < b
                } else {
                    a <= b
                }));
            }
            Ok(Value::Int(
                match op {
                    Add(_) => a.checked_add(b),
                    Sub(_) => a.checked_sub(b),
                    Mul(_) => a.checked_mul(b),
                    Div(_) => a.checked_div(b),
                    Rem(_) => a.checked_rem(b),
                    _ => None,
                }
                .ok_or("arithmetic overflow or zero divisor")?,
            ))
        }
        #[cfg(not(feature = "without-byte"))]
        (Type::Byte, Value::Byte(a), Value::Byte(b)) => {
            if matches!(op, Lt(_) | Le(_)) {
                return Ok(Value::Bool(if matches!(op, Lt(_)) {
                    a < b
                } else {
                    a <= b
                }));
            }
            Ok(Value::Byte(
                match op {
                    Add(_) => a.checked_add(b),
                    Sub(_) => a.checked_sub(b),
                    Mul(_) => a.checked_mul(b),
                    Div(_) => a.checked_div(b),
                    Rem(_) => a.checked_rem(b),
                    _ => None,
                }
                .ok_or("byte arithmetic overflow or zero divisor")?,
            ))
        }
        #[cfg(not(feature = "without-float64"))]
        (Type::Float64, Value::Float64(a), Value::Float64(b)) => {
            let (a, b) = (f64::from_bits(a), f64::from_bits(b));
            if matches!(op, Lt(_) | Le(_)) {
                return Ok(Value::Bool(if matches!(op, Lt(_)) {
                    a < b
                } else {
                    a <= b
                }));
            }
            if matches!(op, Div(_) | Rem(_)) && b == 0.0 {
                return Err("zero divisor".into());
            }
            Value::float(match op {
                Add(_) => a + b,
                Sub(_) => a - b,
                Mul(_) => a * b,
                Div(_) => a / b,
                Rem(_) => a % b,
                _ => return Err("invalid float operation".into()),
            })
        }
        _ => Err("numeric operand mismatch".into()),
    }
}

/// Negates `v` (`Value`) when it is an integer or float64.
/// Returns the resulting `Value`.
///
/// # Errors
///
/// Rejects unsupported types, integer negation overflow, and non-finite
/// floating-point results.
pub fn negate(v: Value) -> Result<Value> {
    match v {
        Value::Float(w, bytes) => crate::float::negate(w, &bytes),
        #[cfg(not(feature = "without-int"))]
        Value::Int(n) => Ok(Value::Int(n.checked_neg().ok_or("arithmetic overflow")?)),
        #[cfg(not(feature = "without-float64"))]
        Value::Float64(n) => Value::float(-f64::from_bits(n)),
        _ => Err("invalid negation".into()),
    }
}

#[cfg(all(test, feature = "without-float64"))]
#[test]
fn hard_compilation_excludes_float_arithmetic() {
    let value = Value::Float64(1.0f64.to_bits());
    assert!(numeric_binary(&Op::Add(Type::Float64), value.clone(), value.clone()).is_err());
    assert!(negate(value).is_err());
}

#[cfg(all(test, feature = "without-map"))]
#[test]
fn hard_compilation_excludes_map_construction_and_removal() {
    let ty = Type::Map(
        std::sync::Arc::new(Type::String),
        std::sync::Arc::new(Type::Int),
    );
    assert!(Value::make(ty, vec![]).is_err());
    let mut operands = vec![];
    assert!(!execute(&Op::RemoveKey, &mut operands).unwrap());
}
