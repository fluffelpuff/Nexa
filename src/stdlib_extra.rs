//! Pure, platform-independent operations. All variable-length values are bounded
//! by the VM before entry and again on return. No I/O, host imports or entropy.
use crate::*;
use std::sync::Arc;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const BASE64_URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub(super) fn b64_encode(raw: &[u8]) -> Result<String> {
    base64_encode(raw, BASE64, true)
}

pub(super) fn b64_url_encode(raw: &[u8]) -> Result<String> {
    base64_encode(raw, BASE64_URL, false)
}

fn base64_encode(raw: &[u8], alphabet: &[u8; 64], padded: bool) -> Result<String> {
    let len = raw
        .len()
        .div_ceil(3)
        .checked_mul(4)
        .ok_or("base64 length overflow")?;
    let padding = (3 - raw.len() % 3) % 3;
    let len = if padded { len } else { len - padding };
    if len > MAX_TEXT {
        return Err("string size limit".into());
    }
    let mut out = String::new();
    out.try_reserve_exact(len)
        .map_err(|_| "base64 allocation failed")?;
    for chunk in raw.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        out.push(alphabet[(a >> 2) as usize] as char);
        out.push(alphabet[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(alphabet[(((b & 15) << 2) | (c >> 6)) as usize] as char);
        } else if padded {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(alphabet[(c & 63) as usize] as char);
        } else if padded {
            out.push('=');
        }
    }
    Ok(out)
}

pub(super) fn b64_decode(s: &str) -> Result<Vec<u8>> {
    base64_decode(s, false)
}

pub(super) fn b64_url_decode(s: &str) -> Result<Vec<u8>> {
    base64_decode(s, true)
}

fn base64_decode(s: &str, url: bool) -> Result<Vec<u8>> {
    let digit = |c: u8| -> Result<u8> {
        match c {
            b'A'..=b'Z' => Ok(c - b'A'),
            b'a'..=b'z' => Ok(c - b'a' + 26),
            b'0'..=b'9' => Ok(c - b'0' + 52),
            b'+' if !url => Ok(62),
            b'/' if !url => Ok(63),
            b'-' if url => Ok(62),
            b'_' if url => Ok(63),
            _ => Err("invalid base64 digit".into()),
        }
    };
    let input = s.as_bytes();
    if (!url && input.len() % 4 != 0) || input.len() % 4 == 1 {
        return Err("invalid base64 length".into());
    }
    let mut out = Vec::new();
    let total = input.len().div_ceil(4);
    for (i, p) in input.chunks(4).enumerate() {
        let a = digit(p[0])?;
        let b = digit(p[1])?;
        let pad = if url {
            4 - p.len()
        } else if p[2] == b'=' {
            if p[3] != b'=' {
                return Err("invalid base64 padding".into());
            }
            2
        } else if p[3] == b'=' {
            1
        } else {
            0
        };
        // Nonzero unused bits would admit multiple spellings of the same bytes.
        if (pad != 0 && i + 1 != total) || (pad == 2 && b & 15 != 0) {
            return Err("invalid base64 padding".into());
        }
        let c = if pad == 2 { 0 } else { digit(p[2])? };
        if pad == 1 && c & 3 != 0 {
            return Err("invalid base64 padding".into());
        }
        let d = if pad != 0 { 0 } else { digit(p[3])? };
        if out.len() + 3 - pad > data::MAX_COLLECTION {
            return Err("collection limit".into());
        }
        out.push((a << 2) | (b >> 4));
        if pad < 2 {
            out.push((b << 4) | (c >> 2));
        }
        if pad == 0 {
            out.push((c << 6) | d);
        }
    }
    Ok(out)
}

/// Extracts an `f64` from the stored IEEE 754 bits in `v` (`&Value`). Returns
/// `Result<f64>`; rejects non-float values.
pub(super) fn float(v: &Value) -> Result<f64> {
    match v {
        Value::Float64(n) => Ok(f64::from_bits(*n)),
        _ => Err("expected float64".into()),
    }
}

/// Formats signed integer `value` (`i64`) in radix `base` (`i64`) using lowercase digits.
/// Returns `Result<String>`; rejects bases outside 2 through 36 or invalid UTF-8 output.
pub(super) fn radix(value: i64, base: i64) -> Result<String> {
    if !(2..=36).contains(&base) {
        return Err("invalid radix".into());
    }
    let mut digits = Vec::with_capacity(65);
    // Use unsigned magnitude to support the minimum signed integer without overflow.
    let mut n = value.unsigned_abs();
    let b = base as u64;
    loop {
        let d = (n % b) as u8;
        digits.push(if d < 10 { b'0' + d } else { b'a' + d - 10 });
        n /= b;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        digits.push(b'-');
    }
    digits.reverse();
    String::from_utf8(digits).map_err(|_| "invalid format".into())
}

/// Strict RFC 8259 JSON validation with structural and format checks. It does
/// not coerce JSON into a dynamic guest type or accept trailing input.
pub(super) struct Json<'a> {
    pub(super) s: &'a [u8],
    pub(super) p: usize,
}
impl<'a> Json<'a> {
    /// Advances this JSON parser past RFC 8259 whitespace. Returns `()` and updates the
    /// input cursor without consuming non-whitespace bytes.
    pub(super) fn ws(&mut self) {
        while matches!(self.s.get(self.p), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.p += 1;
        }
    }

    /// Consumes byte `c` (`u8`) if it is next in the input. Returns `bool`; the cursor
    /// advances by one only on a match.
    pub(super) fn take(&mut self, c: u8) -> bool {
        if self.s.get(self.p) == Some(&c) {
            self.p += 1;
            true
        } else {
            false
        }
    }

    /// Requires the next input byte to equal `c` (`u8`). Returns `Result<()>`; advances the
    /// cursor on success and returns a syntax error without advancing on mismatch.
    pub(super) fn expect(&mut self, c: u8) -> Result<()> {
        if self.take(c) {
            Ok(())
        } else {
            Err("invalid JSON syntax".into())
        }
    }

    /// Consumes exact byte sequence `lit` (`&[u8]`) at the current cursor. Returns
    /// `Result<()>`; a mismatched or truncated literal is rejected without advancing.
    pub(super) fn literal(&mut self, lit: &[u8]) -> Result<()> {
        if self.s.get(self.p..).is_some_and(|s| s.starts_with(lit)) {
            self.p += lit.len();
            Ok(())
        } else {
            Err("invalid JSON literal".into())
        }
    }

    /// Reads four hexadecimal input bytes as a Unicode escape unit. Returns `Result<u16>`;
    /// rejects truncated or non-hexadecimal input. The cursor may advance before an error.
    fn hex4(&mut self) -> Result<u16> {
        let mut n = 0u16;
        for _ in 0..4 {
            let c = *self.s.get(self.p).ok_or("truncated JSON escape")?;
            self.p += 1;
            n = (n << 4)
                | u16::from(match c {
                    b'0'..=b'9' => c - b'0',
                    b'a'..=b'f' => c - b'a' + 10,
                    b'A'..=b'F' => c - b'A' + 10,
                    _ => return Err("invalid JSON escape".into()),
                });
        }
        Ok(n)
    }

    /// Consumes and decodes one quoted JSON string, including Unicode surrogate pairs.
    /// Returns `Result<String>`; rejects unterminated strings, control bytes, malformed
    /// escapes, invalid Unicode scalars and invalid UTF-8. Advances the cursor, including
    /// on partial failure.
    pub(super) fn string(&mut self) -> Result<String> {
        self.expect(b'"')?;
        let mut out = Vec::new();
        loop {
            let c = *self.s.get(self.p).ok_or("unterminated JSON string")?;
            self.p += 1;
            match c {
                b'"' => return String::from_utf8(out).map_err(|_| "invalid JSON UTF-8".into()),
                0..=31 => return Err("JSON control character".into()),
                b'\\' => {
                    let esc = *self.s.get(self.p).ok_or("truncated JSON escape")?;
                    self.p += 1;
                    match esc {
                        b'"' | b'\\' | b'/' => out.push(esc),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'n' => out.push(10),
                        b'r' => out.push(13),
                        b't' => out.push(9),
                        b'u' => {
                            let a = self.hex4()?;
                            // Combine UTF-16 surrogate pairs before converting to a
                            // Unicode scalar.
                            let code = if (0xd800..=0xdbff).contains(&a) {
                                self.expect(b'\\')?;
                                self.expect(b'u')?;
                                let b = self.hex4()?;
                                if !(0xdc00..=0xdfff).contains(&b) {
                                    return Err("invalid JSON surrogate".into());
                                }
                                0x10000 + ((u32::from(a) - 0xd800) << 10) + (u32::from(b) - 0xdc00)
                            } else {
                                u32::from(a)
                            };
                            let ch = char::from_u32(code).ok_or("invalid JSON scalar")?;
                            out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                        }
                        _ => return Err("invalid JSON escape".into()),
                    }
                }
                _ => out.push(c),
            }
        }
    }

    /// Consumes consecutive ASCII decimal digits at the current cursor. Returns `bool`
    /// indicating whether at least one digit was consumed.
    fn digits(&mut self) -> bool {
        let start = self.p;
        while self.s.get(self.p).is_some_and(u8::is_ascii_digit) {
            self.p += 1;
        }
        self.p != start
    }

    /// Consumes a JSON number token without numeric conversion. Returns `Result<()>`;
    /// rejects missing integer, fraction or exponent digits. Delimiter and trailing-input
    /// validation remain with the caller. Advances the cursor, including on failure.
    pub(super) fn number(&mut self) -> Result<()> {
        self.take(b'-');
        if !self.take(b'0') && !self.digits() {
            return Err("invalid JSON number".into());
        }
        if self.take(b'.') && !self.digits() {
            return Err("invalid JSON fraction".into());
        }
        if self.take(b'e') || self.take(b'E') {
            if !self.take(b'+') {
                self.take(b'-');
            }
            if !self.digits() {
                return Err("invalid JSON exponent".into());
            }
        }
        Ok(())
    }

    /// Validates one JSON value at nesting `depth` (`usize`). Returns `Result<()>`; rejects
    /// invalid syntax, duplicate object keys and exceeded depth, node or collection limits.
    /// Advances the cursor, even on partial failure.
    pub(super) fn value(&mut self) -> Result<()> {
        enum Step {
            Value,
            Array(usize),
            Object(std::collections::BTreeSet<String>),
        }
        let mut pending = vec![Step::Value];
        while let Some(step) = pending.pop() {
            self.ws();
            match step {
                Step::Value => match self.s.get(self.p).copied() {
                    Some(b'"') => {
                        self.string()?;
                    }
                    Some(b't') => self.literal(b"true")?,
                    Some(b'f') => self.literal(b"false")?,
                    Some(b'n') => self.literal(b"null")?,
                    Some(b'-' | b'0'..=b'9') => self.number()?,
                    Some(b'[') => {
                        self.p += 1;
                        pending.push(Step::Array(0));
                    }
                    Some(b'{') => {
                        self.p += 1;
                        pending.push(Step::Object(std::collections::BTreeSet::new()));
                    }
                    _ => return Err("invalid JSON value".into()),
                },
                Step::Array(count) => {
                    if self.take(b']') {
                        continue;
                    }
                    if count != 0 {
                        self.expect(b',')?;
                    }
                    if count >= data::MAX_COLLECTION {
                        return Err("JSON collection limit".into());
                    }
                    pending.push(Step::Array(count + 1));
                    pending.push(Step::Value);
                }
                Step::Object(mut keys) => {
                    if self.take(b'}') {
                        continue;
                    }
                    if !keys.is_empty() {
                        self.expect(b',')?;
                    }
                    self.ws();
                    let key = self.string()?;
                    if !keys.insert(key) {
                        return Err("duplicate JSON key".into());
                    }
                    if keys.len() > data::MAX_COLLECTION {
                        return Err("JSON collection limit".into());
                    }
                    self.ws();
                    self.expect(b':')?;
                    pending.push(Step::Object(keys));
                    pending.push(Step::Value);
                }
            }
        }
        Ok(())
    }
}

/// Creates a `Json` parser borrowing UTF-8 text `s` (`&str`), starting at byte zero with
/// the caller-provided text. Returns `Json<'_>`.
pub(super) fn parser(s: &str) -> Json<'_> {
    Json {
        s: s.as_bytes(),
        p: 0,
    }
}

/// Validates one complete JSON document `s` (`&str`). Returns `Result<()>`; propagates
/// syntax, duplicate key and complexity errors and rejects trailing non-whitespace data.
pub(super) fn validate_json(s: &str) -> Result<()> {
    let mut p = parser(s);
    p.value()?;
    p.ws();
    if p.p != p.s.len() {
        return Err("trailing JSON data".into());
    }
    Ok(())
}

/// Decodes a single quoted JSON string from `s` (`&str`), allowing surrounding JSON
/// whitespace. Returns `Result<String>`; rejects malformed strings and trailing data.
pub(super) fn unquote_json(s: &str) -> Result<String> {
    let mut p = parser(s);
    p.ws();
    let value = p.string()?;
    p.ws();
    if p.p != p.s.len() {
        return Err("trailing JSON data".into());
    }
    Ok(value)
}

/// Escapes `s` (`&str`) as a quoted JSON string. Returns `Result<String>`; rejects
/// excessive encoded text length or formatting errors.
pub(super) fn quote_json(s: &str) -> Result<String> {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < '\u{20}' => {
                use std::fmt::Write;
                write!(&mut out, "\\u{:04x}", c as u32).map_err(|_| "JSON format")?;
            }
            c => out.push(c),
        }
        if out.len() >= MAX_TEXT {
            return Err("string size limit".into());
        }
    }
    out.push('"');
    Ok(out)
}

/// Typed serialization of existing immutable VM values; unsupported map key
/// types and tuples are rejected rather than silently changing the contract.
///
/// Serializes validated guest value `v` (`&Value`) into JSON. Returns `Result<String>`;
/// rejects invalid values, unsupported types, excessive nesting and oversized output.
pub(super) fn encode_json(v: &Value) -> Result<String> {
    encode_json_with_storage_budget(v, &mut { usize::MAX })
}

pub(super) fn encode_json_with_storage_budget(v: &Value, remaining: &mut usize) -> Result<String> {
    /// Appends fragment `s` (`&str`) to output `out` (`&mut String`) within the guest text
    /// limit. Returns `Result<()>`; leaves output unchanged when the fragment exceeds the
    /// limit.
    fn push(out: &mut String, s: &str) -> Result<()> {
        if out.len() + s.len() > MAX_TEXT {
            return Err("string size limit".into());
        }
        out.push_str(s);
        Ok(())
    }

    enum Step {
        Visit(Value),
        Text(String),
    }
    let mut pending = vec![Step::Visit(v.clone())];
    let mut out = String::new();
    v.validate()?;
    while let Some(step) = pending.pop() {
        match step {
            Step::Text(text) => push(&mut out, &text)?,
            Step::Visit(value) => match &value {
                Value::Int(n) => push(&mut out, &n.to_string())?,
                Value::Byte(n) => push(&mut out, &n.to_string())?,
                Value::Float64(n) => push(&mut out, &f64::from_bits(*n).to_string())?,
                Value::Bool(b) => push(&mut out, if *b { "true" } else { "false" })?,
                Value::String(s) => push(&mut out, &quote_json(s)?)?,
                Value::Optional(_, None) => push(&mut out, "null")?,
                Value::Optional(_, Some(x)) => pending.push(Step::Visit(x.as_ref().clone())),
                Value::Sequence(_, items) => {
                    push(&mut out, "[")?;
                    pending.push(Step::Text("]".into()));
                    for (i, item) in items.iter().enumerate().rev() {
                        pending.push(Step::Visit(item.clone()));
                        if i != 0 {
                            pending.push(Step::Text(",".into()));
                        }
                    }
                }
                Value::Record(Type::Struct(_, fields), storage) => {
                    let items = storage.fields_with_storage_budget(remaining)?;
                    push(&mut out, "{")?;
                    pending.push(Step::Text("}".into()));
                    for (i, ((name, _), item)) in fields.iter().zip(items.iter()).enumerate().rev()
                    {
                        pending.push(Step::Visit(item.clone()));
                        pending.push(Step::Text(":".into()));
                        pending.push(Step::Text(quote_json(name)?));
                        if i != 0 {
                            pending.push(Step::Text(",".into()));
                        }
                    }
                }
                Value::Map(Type::Map(k, _), items) if **k == Type::String => {
                    push(&mut out, "{")?;
                    pending.push(Step::Text("}".into()));
                    for (i, (key, item)) in items.iter().enumerate().rev() {
                        pending.push(Step::Visit(item.clone()));
                        pending.push(Step::Text(":".into()));
                        pending.push(Step::Visit(key.clone()));
                        if i != 0 {
                            pending.push(Step::Text(",".into()));
                        }
                    }
                }
                _ => return Err("unsupported JSON type".into()),
            },
        }
    }
    Ok(out)
}

/// JSON string maps are a bounded, typed decoding subset, not a dynamic any.
///
/// Decodes JSON object `s` (`&str`) into a guest string-to-string map. Returns
/// `Result<Value>`; rejects malformed or non-string members, excessive collections,
/// trailing data and invalid map construction.
pub(super) fn decode_string_map(s: &str) -> Result<Value> {
    let mut p = parser(s);
    p.ws();
    p.expect(b'{')?;
    p.ws();
    let mut items = Vec::new();
    if !p.take(b'}') {
        loop {
            if items.len() / 2 >= data::MAX_COLLECTION {
                return Err("collection limit".into());
            }
            p.ws();
            let key = p.string()?;
            p.ws();
            p.expect(b':')?;
            p.ws();
            let value = p.string()?;
            items.push(Value::text(&key)?);
            items.push(Value::text(&value)?);
            p.ws();
            if p.take(b'}') {
                break;
            }
            p.expect(b',')?;
        }
    }
    p.ws();
    if p.p != p.s.len() {
        return Err("trailing JSON data".into());
    }
    Value::make(
        Type::Map(Arc::new(Type::String), Arc::new(Type::String)),
        items,
    )
}

/// The JSON type algebra is explicit, rather than a dynamically typed `any`.
/// Interface implementation records and nested optionals are not a JSON schema.
///
/// Checks that guest type `ty` (`&Type`) is valid and belongs to the supported typed JSON
/// schema. Returns `Result<()>`; rejects invalid types, unsupported variants, internal
/// fields and excessive nesting.
pub(super) fn validate_json_type(ty: &Type) -> Result<()> {
    ty.validate()?;
    let mut pending = vec![ty];
    while let Some(item) = pending.pop() {
        match item {
            Type::Int | Type::Byte | Type::Float64 | Type::Bool | Type::String => {}
            Type::Array(_, inner) | Type::Slice(inner) => pending.push(inner),
            Type::Optional(inner) if !matches!(inner.as_ref(), Type::Optional(_)) => {
                pending.push(inner)
            }
            Type::Map(key, inner) if key.as_ref() == &Type::String => pending.push(inner),
            Type::Struct(_, fields) => {
                for (name, field) in fields.iter().rev() {
                    if name.starts_with("_nexa_") {
                        return Err("unsupported internal JSON field".into());
                    }
                    pending.push(field);
                }
            }
            _ => return Err("unsupported JSON type".into()),
        }
    }
    Ok(())
}

/// Parse directly into the verified type, with exact fields and no coercion.
/// No intermediate unbounded JSON tree is built. Duplicate keys, trailing
/// input, unknown/missing fields, overflow and excessive depth are errors.
///
/// Decodes JSON directly into a concrete guest type.
#[cfg(test)]
pub(super) fn decode_json(s: &str, ty: &Type) -> Result<Value> {
    decode_json_with_storage_budget(s, ty, &mut { usize::MAX })
}

pub(super) fn decode_json_with_storage_budget(
    s: &str,
    ty: &Type,
    remaining: &mut usize,
) -> Result<Value> {
    enum Step<'a> {
        Read(&'a Type),
        Optional(&'a Type),
        Array {
            ty: &'a Type,
            inner: &'a Type,
            items: Vec<Value>,
            after: bool,
        },
        Map {
            ty: &'a Type,
            inner: &'a Type,
            keys: std::collections::BTreeSet<String>,
            items: Vec<Value>,
            after: bool,
        },
        Struct {
            ty: &'a Type,
            fields: &'a [(String, Type)],
            items: Vec<Option<Value>>,
            after: Option<usize>,
            seen: usize,
        },
    }
    validate_json_type(ty)?;
    let mut p = parser(s);
    let mut pending = vec![Step::Read(ty)];
    let mut built = Vec::<Value>::new();
    while let Some(step) = pending.pop() {
        p.ws();
        match step {
            Step::Read(ty) => match ty {
                Type::String => {
                    let text = p.string()?;

                    built.push(Value::text(&text)?);
                }
                Type::Bool => {
                    if p.s.get(p.p) == Some(&b't') {
                        p.literal(b"true")?;
                        built.push(Value::Bool(true));
                    } else {
                        p.literal(b"false")?;
                        built.push(Value::Bool(false));
                    }
                }
                Type::Int | Type::Byte | Type::Float64 => {
                    let start = p.p;
                    p.number()?;
                    let token =
                        std::str::from_utf8(&p.s[start..p.p]).map_err(|_| "invalid JSON number")?;
                    built.push(match ty {
                        Type::Int => {
                            Value::Int(token.parse::<i64>().map_err(|_| "invalid JSON int")?)
                        }
                        Type::Byte => {
                            Value::Byte(token.parse::<u8>().map_err(|_| "invalid JSON byte")?)
                        }
                        _ => {
                            Value::float(token.parse::<f64>().map_err(|_| "invalid JSON float64")?)?
                        }
                    });
                }
                Type::Optional(inner) => {
                    if p.s.get(p.p) == Some(&b'n') {
                        p.literal(b"null")?;
                        built.push(Value::make(ty.clone(), vec![])?);
                    } else {
                        pending.push(Step::Optional(ty));
                        pending.push(Step::Read(inner));
                    }
                }
                Type::Array(_, inner) | Type::Slice(inner) => {
                    p.expect(b'[')?;
                    pending.push(Step::Array {
                        ty,
                        inner,
                        items: Vec::new(),
                        after: false,
                    });
                }
                Type::Map(key, inner) if key.as_ref() == &Type::String => {
                    p.expect(b'{')?;
                    pending.push(Step::Map {
                        ty,
                        inner,
                        keys: std::collections::BTreeSet::new(),
                        items: Vec::new(),
                        after: false,
                    });
                }
                Type::Struct(_, fields) => {
                    p.expect(b'{')?;

                    pending.push(Step::Struct {
                        ty,
                        fields,
                        items: vec![None; fields.len()],
                        after: None,
                        seen: 0,
                    });
                }
                _ => return Err("unsupported JSON type".into()),
            },
            Step::Optional(ty) => {
                let value = built.pop().ok_or("invalid JSON value")?;
                built.push(Value::make(ty.clone(), vec![value])?);
            }
            Step::Array {
                ty,
                inner,
                mut items,
                after,
            } => {
                if after {
                    items.push(built.pop().ok_or("invalid JSON array")?);
                }
                p.ws();
                if p.take(b']') {
                    built.push(Value::make(ty.clone(), items)?);
                    continue;
                }
                if after {
                    p.expect(b',')?;
                }
                if items.len() >= data::MAX_COLLECTION {
                    return Err("JSON collection limit".into());
                }
                pending.push(Step::Array {
                    ty,
                    inner,
                    items,
                    after: true,
                });
                pending.push(Step::Read(inner));
            }
            Step::Map {
                ty,
                inner,
                mut keys,
                mut items,
                after,
            } => {
                if after {
                    items.push(built.pop().ok_or("invalid JSON map")?);
                }
                p.ws();
                if p.take(b'}') {
                    built.push(Value::make(ty.clone(), items)?);
                    continue;
                }
                if after {
                    p.expect(b',')?;
                }
                if keys.len() >= data::MAX_COLLECTION {
                    return Err("JSON collection limit".into());
                }
                p.ws();
                let key = p.string()?;

                if !keys.insert(key.clone()) {
                    return Err("duplicate JSON key".into());
                }
                p.ws();
                p.expect(b':')?;
                items.push(Value::text(&key)?);
                pending.push(Step::Map {
                    ty,
                    inner,
                    keys,
                    items,
                    after: true,
                });
                pending.push(Step::Read(inner));
            }
            Step::Struct {
                ty,
                fields,
                mut items,
                after,
                seen,
            } => {
                if let Some(index) = after {
                    items[index] = Some(built.pop().ok_or("invalid JSON struct")?);
                }
                p.ws();
                if p.take(b'}') {
                    let values = items
                        .into_iter()
                        .map(|v| v.ok_or_else(|| "missing JSON struct field".to_owned()))
                        .collect::<Result<Vec<_>>>()?;
                    built.push(Value::record_with_storage_budget(
                        ty.clone(),
                        values,
                        remaining,
                    )?);
                    continue;
                }
                if seen != 0 {
                    p.expect(b',')?;
                }
                p.ws();
                let key = p.string()?;
                let index = fields
                    .iter()
                    .position(|(name, _)| name == &key)
                    .ok_or("unknown JSON struct field")?;
                if items[index].is_some() {
                    return Err("duplicate JSON key".into());
                }
                p.ws();
                p.expect(b':')?;
                pending.push(Step::Struct {
                    ty,
                    fields,
                    items,
                    after: Some(index),
                    seen: seen + 1,
                });
                pending.push(Step::Read(&fields[index].1));
            }
        }
    }
    p.ws();
    if p.p != p.s.len() {
        return Err("trailing JSON data".into());
    }
    let value = built.pop().ok_or("invalid JSON value")?;
    value.validate()?;
    Ok(value)
}

#[cfg(test)]
mod depth_tests {
    use super::*;

    #[test]
    fn typed_json_charges_record_creation_and_nested_field_materialization() {
        let inner = Type::Struct("JsonInner".into(), vec![("n".into(), Type::Int)].into());
        let outer = Type::Struct(
            "JsonOuter".into(),
            vec![("child".into(), inner.clone())].into(),
        );
        let inner_size = crate::native_abi::RecordStorage::allocation_size(&inner).unwrap();
        let outer_size = crate::native_abi::RecordStorage::allocation_size(&outer).unwrap();
        let json = r#"{"child":{"n":7}}"#;
        let mut remaining = inner_size + outer_size - 1;
        assert!(decode_json_with_storage_budget(json, &outer, &mut remaining).is_err());
        let mut remaining = inner_size + outer_size;
        let record = decode_json_with_storage_budget(json, &outer, &mut remaining).unwrap();
        assert_eq!(remaining, 0);
        let mut remaining = inner_size - 1;
        assert!(encode_json_with_storage_budget(&record, &mut remaining).is_err());
        let mut remaining = inner_size;
        assert_eq!(
            encode_json_with_storage_budget(&record, &mut remaining).unwrap(),
            json
        );
        assert_eq!(remaining, 0);
    }

    #[test]
    fn typed_json_accepts_deep_array_values() {
        let mut ty = Type::Int;
        let mut value = Value::Int(7);
        for _ in 0..32 {
            ty = Type::Array(1, Arc::new(ty));
            value = Value::make(ty.clone(), vec![value]).unwrap();
        }
        let json = format!("{}7{}", "[".repeat(32), "]".repeat(32));
        assert_eq!(encode_json(&value).unwrap(), json);
        let decoded = decode_json(&json, &ty).unwrap();
        assert_eq!(encode_json(&decoded).unwrap(), json);
    }
}
