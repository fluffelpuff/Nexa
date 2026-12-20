//! Finite IEEE-style binary floating point. Existing binary64 operations retain
//! their native implementation; other widths use exact integer intermediates.
use crate::{Op, Result, Type, Value};
use num_bigint::{BigInt, BigUint, Sign};
use num_traits::{One, ToPrimitive, Zero};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatWidth {
    F8,
    F16,
    F32,
    F128,
    F256,
    F512,
}
impl FloatWidth {
    pub const ALL: [Self; 6] = [
        Self::F8,
        Self::F16,
        Self::F32,
        Self::F128,
        Self::F256,
        Self::F512,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::F8 => "float8",
            Self::F16 => "float16",
            Self::F32 => "float32",
            Self::F128 => "float128",
            Self::F256 => "float256",
            Self::F512 => "float512",
        }
    }
    pub fn tag(self) -> u8 {
        match self {
            Self::F8 => 20,
            Self::F16 => 21,
            Self::F32 => 22,
            Self::F128 => 23,
            Self::F256 => 24,
            Self::F512 => 25,
        }
    }
    pub fn from_tag(tag: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|w| w.tag() == tag)
    }
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|w| w.name() == name)
    }
    pub fn bytes(self) -> usize {
        self.format().0 / 8
    }
    pub fn enabled(self) -> bool {
        match self {
            Self::F8 => !cfg!(feature = "without-float8"),
            Self::F16 => !cfg!(feature = "without-float16"),
            Self::F32 => !cfg!(feature = "without-float32"),
            Self::F128 => !cfg!(feature = "without-float128"),
            Self::F256 => !cfg!(feature = "without-float256"),
            Self::F512 => !cfg!(feature = "without-float512"),
        }
    }
    fn format(self) -> (usize, usize) {
        match self {
            Self::F8 => (8, 5),
            Self::F16 => (16, 5),
            Self::F32 => (32, 8),
            Self::F128 => (128, 15),
            Self::F256 => (256, 19),
            Self::F512 => (512, 23),
        }
    }
}
#[derive(Clone, Copy)]
struct Format {
    bits: usize,
    exponent: usize,
}
impl Format {
    fn of(t: &Type) -> Option<Self> {
        let (bits, exponent) = match t {
            Type::Float64 => (64, 11),
            Type::Float(w) => w.format(),
            _ => return None,
        };
        Some(Self { bits, exponent })
    }
    fn fraction(self) -> usize {
        self.bits - self.exponent - 1
    }
    fn bias(self) -> i32 {
        (1i32 << (self.exponent - 1)) - 1
    }
    fn unpack(self, bytes: &[u8]) -> Result<Parts> {
        if bytes.len() != self.bits / 8 {
            return Err("invalid float width".into());
        }
        let raw = BigUint::from_bytes_le(bytes);
        let p = self.fraction();
        let sign = raw.bit((self.bits - 1) as u64);
        let exp = ((&raw >> p) & ((BigUint::one() << self.exponent) - 1u32))
            .to_i32()
            .ok_or("float exponent")?;
        let mut m = &raw & ((BigUint::one() << p) - 1u32);
        if exp == 2 * self.bias() + 1 {
            return Err("non-finite float".into());
        }
        if exp == 0 && m.is_zero() && sign {
            return Err("noncanonical float zero".into());
        }
        if exp != 0 {
            m |= BigUint::one() << p;
        }
        Ok(Parts {
            sign,
            m,
            e: exp.max(1) - self.bias() - p as i32,
        })
    }
    // Round n/d * 2^e to nearest, ties to even, directly at target precision.
    fn pack(self, sign: bool, n: BigUint, d: BigUint, e: i32) -> Result<Vec<u8>> {
        if d.is_zero() {
            return Err("zero divisor".into());
        }
        if n.is_zero() {
            return Ok(vec![0; self.bits / 8]);
        }
        let p = self.fraction() as i32;
        let mut k = n.bits() as i32 - d.bits() as i32;
        if if k >= 0 {
            n < (&d << (k as usize))
        } else {
            (&n << ((-k) as usize)) < d
        } {
            k -= 1;
        }
        let mut top = k + e;
        if top > self.bias() {
            return Err("non-finite float".into());
        }
        let min = 1 - self.bias();
        if top < min - p - 1 {
            return Ok(vec![0; self.bits / 8]);
        }
        let shift = e - top.max(min) + p;
        let (a, b) = if shift >= 0 {
            (n << (shift as usize), d)
        } else {
            (n, d << ((-shift) as usize))
        };
        let mut q = &a / &b;
        let rem = a % &b;
        let twice = rem << 1usize;
        if twice > b || (twice == b && q.bit(0)) {
            q += 1u32;
        }
        if q.is_zero() {
            return Ok(vec![0; self.bits / 8]);
        }
        top = top.max(min);
        if q.bits() > p as u64 + 1 {
            q >>= 1usize;
            top += 1;
        }
        if top > self.bias() {
            return Err("non-finite float".into());
        }
        let hidden = BigUint::one() << (p as usize);
        if q >= hidden {
            q -= hidden;
            q |= BigUint::from((top + self.bias()) as u32) << (p as usize);
        }
        if sign {
            q |= BigUint::one() << (self.bits - 1);
        }
        let mut bytes = q.to_bytes_le();
        bytes.resize(self.bits / 8, 0);
        Ok(bytes)
    }
}
struct Parts {
    sign: bool,
    m: BigUint,
    e: i32,
}
impl Parts {
    fn signed(&self) -> BigInt {
        BigInt::from_biguint(
            if self.sign { Sign::Minus } else { Sign::Plus },
            self.m.clone(),
        )
    }
    fn order(&self, b: &Self) -> Ordering {
        if self.m.is_zero() && b.m.is_zero() {
            return Ordering::Equal;
        }
        if self.sign != b.sign {
            return if self.sign {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let order = if self.m.is_zero() {
            Ordering::Less
        } else if b.m.is_zero() {
            Ordering::Greater
        } else {
            let a_top = self.m.bits() as i32 + self.e;
            let b_top = b.m.bits() as i32 + b.e;
            a_top.cmp(&b_top).then_with(|| {
                let e = self.e.min(b.e);
                (&self.m << ((self.e - e) as usize)).cmp(&(&b.m << ((b.e - e) as usize)))
            })
        };
        if self.sign {
            order.reverse()
        } else {
            order
        }
    }
}
pub fn validate(w: FloatWidth, bytes: &[u8]) -> Result<()> {
    Format::of(&Type::Float(w))
        .unwrap()
        .unpack(bytes)
        .map(|_| ())
}
pub fn from_bytes(w: FloatWidth, bytes: Vec<u8>) -> Result<Value> {
    validate(w, &bytes)?;
    Ok(Value::Float(w, bytes.into()))
}
fn enabled(t: &Type) -> bool {
    match t {
        Type::Float(w) => w.enabled(),
        Type::Float64 => !cfg!(feature = "without-float64"),
        Type::Int => !cfg!(feature = "without-int"),
        Type::Byte => !cfg!(feature = "without-byte"),
        _ => false,
    }
}
fn unpack(v: &Value) -> Result<Parts> {
    match v {
        Value::Float(w, bytes) => Format::of(&Type::Float(*w)).unwrap().unpack(bytes),
        Value::Float64(bits) => Format::of(&Type::Float64)
            .unwrap()
            .unpack(&bits.to_le_bytes()),
        Value::Int(n) => Ok(Parts {
            sign: *n < 0,
            m: BigUint::from(n.unsigned_abs()),
            e: 0,
        }),
        Value::Byte(n) => Ok(Parts {
            sign: false,
            m: BigUint::from(*n),
            e: 0,
        }),
        _ => Err("numeric conversion required".into()),
    }
}
fn pack(t: &Type, sign: bool, n: BigUint, d: BigUint, e: i32) -> Result<Value> {
    let f = Format::of(t).ok_or("expected float type")?;
    let bytes = f.pack(sign, n, d, e)?;
    match t {
        Type::Float(w) => from_bytes(*w, bytes),
        Type::Float64 => Ok(Value::Float64(u64::from_le_bytes(
            bytes.try_into().map_err(|_| "float64 width")?,
        ))),
        _ => unreachable!(),
    }
}
pub fn convert(v: Value, t: &Type) -> Result<Value> {
    if !enabled(&v.ty()) || !enabled(t) {
        return Err("disabled numeric type".into());
    }
    let p = unpack(&v)?;
    if Format::of(t).is_some() {
        return pack(t, p.sign, p.m, BigUint::one(), p.e);
    }
    // Preserve the existing conversion range checks, including negative byte fractions.
    let limit = match t {
        Type::Int => {
            if p.sign {
                1u64 << 63
            } else {
                (1u64 << 63) - 1
            }
        }
        Type::Byte if !p.sign => 255,
        _ => return Err("numeric conversion out of range".into()),
    };
    let bound = Parts {
        sign: p.sign,
        m: BigUint::from(if matches!(t, Type::Byte) {
            256
        } else {
            1u64 << 63
        }),
        e: 0,
    };
    let order = p.order(&bound);
    if (!p.sign && order != Ordering::Less) || (p.sign && order == Ordering::Less) {
        return Err("numeric conversion out of range".into());
    }
    if !p.m.is_zero() && p.m.bits() as i32 + p.e > 64 {
        return Err("numeric conversion out of range".into());
    }
    let m = if p.e >= 0 {
        p.m << (p.e as usize)
    } else {
        p.m >> ((-p.e) as usize)
    };
    let n = m
        .to_u64()
        .filter(|n| *n <= limit)
        .ok_or("numeric conversion out of range")?;
    match t {
        Type::Int => Ok(Value::Int(if p.sign {
            if n == 1u64 << 63 {
                i64::MIN
            } else {
                -(n as i64)
            }
        } else {
            n as i64
        })),
        Type::Byte => Ok(Value::Byte(n as u8)),
        _ => unreachable!(),
    }
}
pub fn binary(op: &Op, w: FloatWidth, a: &[u8], b: &[u8]) -> Result<Value> {
    use Op::*;
    if !w.enabled() {
        return Err("disabled float type".into());
    }
    if w == FloatWidth::F32 {
        validate(w, a)?;
        validate(w, b)?;
        let a = f32::from_le_bytes(a.try_into().map_err(|_| "float32 width")?);
        let b = f32::from_le_bytes(b.try_into().map_err(|_| "float32 width")?);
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
        let n = match op {
            Add(_) => a + b,
            Sub(_) => a - b,
            Mul(_) => a * b,
            Div(_) => a / b,
            Rem(_) => a % b,
            _ => return Err("invalid float operation".into()),
        };
        if !n.is_finite() {
            return Err("non-finite float".into());
        }
        return from_bytes(w, (if n == 0.0 { 0f32 } else { n }).to_le_bytes().to_vec());
    }
    let t = Type::Float(w);
    let f = Format::of(&t).unwrap();
    let a = f.unpack(a)?;
    let b = f.unpack(b)?;
    if matches!(op, Lt(_) | Le(_)) {
        let order = a.order(&b);
        return Ok(Value::Bool(
            order == Ordering::Less || matches!(op, Le(_)) && order == Ordering::Equal,
        ));
    }
    if matches!(op, Div(_) | Rem(_)) && b.m.is_zero() {
        return Err("zero divisor".into());
    }
    let one = BigUint::one();
    match op {
        Add(_) | Sub(_) => {
            let mut b = b;
            if matches!(op, Sub(_)) && !b.m.is_zero() {
                b.sign = !b.sign;
            }
            if a.m.is_zero() {
                return pack(&t, b.sign, b.m, one, b.e);
            }
            if b.m.is_zero() {
                return pack(&t, a.sign, a.m, one, a.e);
            }
            // A gap larger than precision+3 cannot move an already representable
            // operand across its nearest rounding boundary. Avoid exponent-sized shifts.
            let gap = (a.m.bits() as i32 + a.e) - (b.m.bits() as i32 + b.e);
            if gap.abs() > f.fraction() as i32 + 3 {
                let p = if gap > 0 { a } else { b };
                return pack(&t, p.sign, p.m, one, p.e);
            }
            let e = a.e.min(b.e);
            let n = (a.signed() << ((a.e - e) as usize)) + (b.signed() << ((b.e - e) as usize));
            pack(&t, n.sign() == Sign::Minus, n.magnitude().clone(), one, e)
        }
        Mul(_) => pack(&t, a.sign != b.sign, a.m * b.m, one, a.e + b.e),
        Div(_) => pack(&t, a.sign != b.sign, a.m, b.m, a.e - b.e),
        Rem(_) => {
            if a.e >= b.e {
                let pow = BigUint::from(2u32).modpow(&BigUint::from((a.e - b.e) as u32), &b.m);
                pack(&t, a.sign, (a.m * pow) % b.m, one, b.e)
            } else {
                let shift = (b.e - a.e) as usize;
                if b.m.bits() + shift as u64 > a.m.bits() {
                    pack(&t, a.sign, a.m, one, a.e)
                } else {
                    pack(&t, a.sign, a.m % (b.m << shift), one, a.e)
                }
            }
        }
        _ => Err("invalid float operation".into()),
    }
}
pub fn negate(w: FloatWidth, bytes: &[u8]) -> Result<Value> {
    if !w.enabled() {
        return Err("disabled float type".into());
    }
    let mut b = bytes.to_vec();
    let p = Format::of(&Type::Float(w)).unwrap().unpack(bytes)?;
    if !p.m.is_zero() {
        *b.last_mut().unwrap() ^= 0x80;
    }
    from_bytes(w, b)
}
/// Parse the literal directly, never through an intermediate binary64 value.
/// Bound decimal source work; extreme literals can still be constructed by arithmetic or wire bits.
pub fn parse(t: &Type, text: &str) -> Result<Value> {
    if !enabled(t) {
        return Err("disabled float type".into());
    }
    if *t == Type::Float64 {
        return Value::float(text.parse::<f64>().map_err(|_| "invalid float64")?);
    }
    let (sign, text) = if let Some(s) = text.strip_prefix('-') {
        (true, s)
    } else {
        (false, text.strip_prefix('+').unwrap_or(text))
    };
    let (mant, exp) = match text.find(['e', 'E']) {
        Some(i) => (
            &text[..i],
            text[i + 1..]
                .parse::<i32>()
                .map_err(|_| "invalid float exponent")?,
        ),
        None => (text, 0),
    };
    let mut digits = String::new();
    let mut fractional = 0i32;
    let mut dot = false;
    for c in mant.chars() {
        if c == '.' && !dot {
            dot = true;
        } else if c.is_ascii_digit() {
            digits.push(c);
            if dot {
                fractional += 1;
            }
        } else {
            return Err("invalid float literal".into());
        }
    }
    if digits.is_empty() || digits.len() > crate::limits::FLOAT_LITERAL_DIGITS_GUARD {
        return Err("float literal digit limit".into());
    }
    let n = BigUint::parse_bytes(digits.as_bytes(), 10).ok_or("invalid float literal")?;
    if n.is_zero() {
        return pack(t, false, n, BigUint::one(), 0);
    }
    let e = exp.checked_sub(fractional).ok_or("float exponent range")?;
    if e.unsigned_abs() > crate::limits::FLOAT_LITERAL_EXPONENT_GUARD {
        return Err("float decimal literal exponent limit".into());
    }
    let five = BigUint::from(5u32).pow(e.unsigned_abs());
    if e >= 0 {
        pack(t, sign, n * five, BigUint::one(), e)
    } else {
        pack(t, sign, n, five, e)
    }
}
/// Exact text for moderate exponents; bounded hexadecimal scientific text otherwise.
pub fn text(w: FloatWidth, bytes: &[u8]) -> String {
    let Ok(p) = Format::of(&Type::Float(w)).unwrap().unpack(bytes) else {
        return "invalid float".into();
    };
    if p.m.is_zero() {
        return "0".into();
    }
    let sign = if p.sign { "-" } else { "" };
    if p.e.unsigned_abs() > crate::limits::FLOAT_LITERAL_EXPONENT_GUARD {
        return format!("{sign}0x{}p{}", p.m.to_str_radix(16), p.e);
    }
    if p.e >= 0 {
        return format!("{sign}{}", p.m << (p.e as usize));
    }
    let count = (-p.e) as usize;
    let mut s = (p.m * BigUint::from(5u32).pow(count as u32)).to_str_radix(10);
    if s.len() <= count {
        s = format!("{}{}", "0".repeat(count + 1 - s.len()), s);
    }
    s.insert(s.len() - count, '.');
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    format!("{sign}{s}")
}
