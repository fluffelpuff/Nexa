//! Bounded CBOR (RFC 8949) and MessagePack codecs.
//! Both codecs share a bounded value model and the existing JSON lexer.
use crate::Result;
use std::collections::BTreeSet;

const MAX_INPUT: usize = crate::data::MAX_COLLECTION;

enum Node {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Array(Vec<Node>),
    Map(Vec<(String, Node)>),
    Wide(i128),
    Bits(u8, u64),
    Binary(Vec<u8>),
    Tag(u64, Box<Node>),
    Simple(u8),
    Extension(i8, Vec<u8>),
    Pairs(Vec<(Node, Node)>),
}

fn half_float(v: u16) -> f64 {
    let sign = if v & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = (v >> 10) & 31;
    let fraction = f64::from(v & 1023);
    match exponent {
        0 => sign * fraction * 2f64.powi(-24),
        31 if fraction == 0.0 => sign * f64::INFINITY,
        31 => f64::NAN,
        _ => sign * (1024.0 + fraction) * 2f64.powi(i32::from(exponent) - 25),
    }
}

fn finite(n: f64) -> Result<Node> {
    if !n.is_finite() {
        return Err("non-finite data format number".into());
    }
    Ok(Node::Float(n))
}

fn json_read(p: &mut super::extra::Json<'_>) -> Result<Node> {
    enum Frame {
        Array(Vec<Node>),
        Map(Vec<(String, Node)>, BTreeSet<String>, Option<String>),
    }
    let mut frames = Vec::new();
    let mut completed: Option<Node> = None;
    loop {
        if let Some(node) = completed.take() {
            match frames.last_mut() {
                Some(Frame::Array(items)) => items.push(node),
                Some(Frame::Map(items, _, key)) => {
                    items.push((key.take().ok_or("invalid JSON map")?, node));
                }
                None => return Ok(node),
            }
        }
        p.ws();
        let close_array = matches!(frames.last(), Some(Frame::Array(_))) && p.take(b']');
        let close_object = matches!(frames.last(), Some(Frame::Map(..))) && p.take(b'}');
        if close_array || close_object {
            completed = Some(match frames.pop().ok_or("invalid JSON value")? {
                Frame::Array(items) => Node::Array(items),
                Frame::Map(items, _, None) => Node::Map(items),
                _ => return Err("invalid JSON value".into()),
            });
            continue;
        }
        match frames.last_mut() {
            Some(Frame::Array(items)) => {
                if !items.is_empty() {
                    p.expect(b',')?;
                }
            }
            Some(Frame::Map(items, keys, key)) => {
                if !items.is_empty() {
                    p.expect(b',')?;
                }

                p.ws();
                let name = p.string()?;
                if !keys.insert(name.clone()) {
                    return Err("duplicate data format key".into());
                }
                *key = Some(name);
                p.ws();
                p.expect(b':')?;
            }
            None => {}
        }

        p.ws();
        match p.s.get(p.p).copied() {
            Some(b'n') => {
                p.literal(b"null")?;
                completed = Some(Node::Null);
            }
            Some(b't') => {
                p.literal(b"true")?;
                completed = Some(Node::Bool(true));
            }
            Some(b'f') => {
                p.literal(b"false")?;
                completed = Some(Node::Bool(false));
            }
            Some(b'"') => {
                completed = Some(Node::Text(p.string()?));
            }
            Some(b'-' | b'0'..=b'9') => {
                let start = p.p;
                p.number()?;
                let raw =
                    std::str::from_utf8(&p.s[start..p.p]).map_err(|_| "invalid JSON number")?;
                completed = Some(if raw.contains(['.', 'e', 'E']) {
                    finite(raw.parse().map_err(|_| "invalid JSON number")?)?
                } else {
                    Node::Int(raw.parse().map_err(|_| "integer outside i64")?)
                });
            }
            Some(b'[') => {
                p.p += 1;
                frames.push(Frame::Array(Vec::new()));
            }
            Some(b'{') => {
                p.p += 1;
                frames.push(Frame::Map(Vec::new(), BTreeSet::new(), None));
            }
            _ => return Err("invalid JSON value".into()),
        }
    }
}

fn json_push(out: &mut String, s: &str) -> Result<()> {
    if out.len().saturating_add(s.len()) > crate::MAX_TEXT {
        return Err("data format output limit".into());
    }
    out.push_str(s);
    Ok(())
}

fn json_write(n: &Node, out: &mut String) -> Result<()> {
    enum Step<'a> {
        Visit(&'a Node),
        Text(String),
    }
    let mut pending = vec![Step::Visit(n)];
    while let Some(step) = pending.pop() {
        match step {
            Step::Text(text) => json_push(out, &text)?,
            Step::Visit(Node::Null) => json_push(out, "null")?,
            Step::Visit(Node::Bool(v)) => json_push(out, if *v { "true" } else { "false" })?,
            Step::Visit(Node::Int(v)) => json_push(out, &v.to_string())?,
            Step::Visit(Node::Float(v)) => {
                let text = v.to_string();
                json_push(out, &text)?;
                if !text.contains(['.', 'e', 'E']) {
                    json_push(out, ".0")?;
                }
            }
            Step::Visit(Node::Text(v)) => json_push(out, &super::extra::quote_json(v)?)?,
            Step::Visit(Node::Array(items)) => {
                json_push(out, "[")?;
                pending.push(Step::Text("]".into()));
                for (i, item) in items.iter().enumerate().rev() {
                    pending.push(Step::Visit(item));
                    if i != 0 {
                        pending.push(Step::Text(",".into()));
                    }
                }
            }
            Step::Visit(Node::Map(items)) => {
                json_push(out, "{")?;
                pending.push(Step::Text("}".into()));
                for (i, (key, value)) in items.iter().enumerate().rev() {
                    pending.push(Step::Visit(value));
                    pending.push(Step::Text(":".into()));
                    pending.push(Step::Text(super::extra::quote_json(key)?));
                    if i != 0 {
                        pending.push(Step::Text(",".into()));
                    }
                }
            }
            Step::Visit(_) => return Err("data type requires extended codec".into()),
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum Format {
    Cbor,
    MessagePack,
}

struct Reader<'a> {
    raw: &'a [u8],
    pos: usize,
    extended: bool,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or("data format length overflow")?;
        let data = self.raw.get(self.pos..end).ok_or("truncated data format")?;
        self.pos = end;
        Ok(data)
    }
    fn uint(&mut self, size: usize) -> Result<u64> {
        Ok(self
            .take(size)?
            .iter()
            .fold(0, |n, &b| (n << 8) | u64::from(b)))
    }
    fn len(&self, n: u64) -> Result<usize> {
        if n > MAX_INPUT as u64 {
            return Err("data format length limit".into());
        }
        Ok(n as usize)
    }
    fn string(&mut self, n: u64) -> Result<Node> {
        let n = self.len(n)?;
        Ok(Node::Text(
            std::str::from_utf8(self.take(n)?)
                .map_err(|_| "invalid data format UTF-8")?
                .to_owned(),
        ))
    }
    fn binary(&mut self, n: u64) -> Result<Node> {
        let n = self.len(n)?;
        Ok(Node::Binary(self.take(n)?.to_vec()))
    }

    fn extension(&mut self, n: u64) -> Result<Node> {
        let kind = self.uint(1)? as i8;
        let n = self.len(n)?;
        let data = self.take(n)?.to_vec();
        normalized_extension(kind, data)
    }

    fn integer(&self, n: i128) -> Result<Node> {
        match i64::try_from(n) {
            Ok(v) => Ok(Node::Int(v)),
            Err(_) if self.extended => Ok(Node::Wide(n)),
            Err(_) => Err("integer outside i64".into()),
        }
    }

    fn indefinite_string(&mut self, major: u8) -> Result<Node> {
        let mut raw = Vec::new();
        while self.raw.get(self.pos) != Some(&0xff) {
            let marker = self.uint(1)? as u8;
            if marker >> 5 != major || marker & 31 == 31 {
                return Err("invalid CBOR string chunk".into());
            }
            let n = self.cbor_arg(marker & 31)?;
            let n = self.len(n)?;
            let chunk = self.take(n)?;
            if major == 3 {
                std::str::from_utf8(chunk).map_err(|_| "invalid CBOR UTF-8 chunk")?;
            }
            push(&mut raw, chunk)?;
        }
        self.pos += 1;
        if major == 2 {
            Ok(Node::Binary(raw))
        } else {
            Ok(Node::Text(
                String::from_utf8(raw).map_err(|_| "invalid CBOR UTF-8")?,
            ))
        }
    }
    fn cbor_arg(&mut self, info: u8) -> Result<u64> {
        match info {
            0..=23 => Ok(u64::from(info)),
            24 => self.uint(1),
            25 => self.uint(2),
            26 => self.uint(4),
            27 => self.uint(8),
            _ => Err("unsupported indefinite or reserved CBOR length".into()),
        }
    }
    fn read(&mut self, format: Format) -> Result<Node> {
        #[derive(Clone, Copy)]
        enum Kind {
            Array,
            Map,
            Pairs,
            Tag(u64),
        }
        enum Piece {
            Value(Node),
            Open(Kind, Option<usize>),
        }
        struct Frame {
            kind: Kind,
            remaining: Option<usize>,
            values: Vec<Node>,
            keys: BTreeSet<Vec<u8>>,
        }
        fn parse_item(r: &mut Reader<'_>, format: Format) -> Result<Piece> {
            let marker = r.uint(1)? as u8;
            let container = |r: &Reader<'_>, len: u64, map: bool| -> Result<Piece> {
                let size = r.len(len)?;
                if size.saturating_mul(if map { 2 } else { 1 }) > r.raw.len().saturating_sub(r.pos)
                {
                    return Err("data format collection limit".into());
                }
                Ok(Piece::Open(
                    if map {
                        if r.extended {
                            Kind::Pairs
                        } else {
                            Kind::Map
                        }
                    } else {
                        Kind::Array
                    },
                    Some(size * if map { 2 } else { 1 }),
                ))
            };
            match format {
                Format::Cbor => {
                    let major = marker >> 5;
                    let info = marker & 31;
                    if r.extended && info == 31 && matches!(major, 2..=5) {
                        return if matches!(major, 2 | 3) {
                            Ok(Piece::Value(r.indefinite_string(major)?))
                        } else {
                            Ok(Piece::Open(
                                if major == 5 { Kind::Pairs } else { Kind::Array },
                                None,
                            ))
                        };
                    }
                    if major == 7 {
                        if r.extended {
                            match info {
                                25..=27 => {
                                    return Ok(Piece::Value(Node::Bits(
                                        2 << (info - 25),
                                        r.uint(2usize << (info - 25))?,
                                    )))
                                }
                                0..=19 | 23 => return Ok(Piece::Value(Node::Simple(info))),
                                24 => {
                                    let n = r.uint(1)? as u8;
                                    if n < 32 {
                                        return Err("invalid CBOR simple value encoding".into());
                                    }
                                    return Ok(Piece::Value(Node::Simple(n)));
                                }
                                _ => {}
                            }
                        }
                        return Ok(Piece::Value(match info {
                            20 => Node::Bool(false),
                            21 => Node::Bool(true),
                            22 => Node::Null,
                            25 => finite(half_float(r.uint(2)? as u16))?,
                            26 => finite(f32::from_bits(r.uint(4)? as u32) as f64)?,
                            27 => finite(f64::from_bits(r.uint(8)?))?,
                            _ => return Err("unsupported CBOR simple value".into()),
                        }));
                    }
                    let n = r.cbor_arg(info)?;
                    match major {
                        0 => Ok(Piece::Value(r.integer(i128::from(n))?)),
                        1 => Ok(Piece::Value(r.integer(-1 - i128::from(n))?)),
                        2 if r.extended => Ok(Piece::Value(r.binary(n)?)),
                        3 => Ok(Piece::Value(r.string(n)?)),
                        4 | 5 => container(r, n, major == 5),
                        6 if r.extended => Ok(Piece::Open(Kind::Tag(n), Some(1))),
                        _ => Err("unsupported CBOR type".into()),
                    }
                }
                Format::MessagePack => match marker {
                    0x00..=0x7f => Ok(Piece::Value(Node::Int(i64::from(marker)))),
                    0xe0..=0xff => Ok(Piece::Value(Node::Int(i64::from(marker as i8)))),
                    0x80..=0x8f => container(r, u64::from(marker & 15), true),
                    0x90..=0x9f => container(r, u64::from(marker & 15), false),
                    0xa0..=0xbf => Ok(Piece::Value(r.string(u64::from(marker & 31))?)),
                    0xc0 => Ok(Piece::Value(Node::Null)),
                    0xc2 => Ok(Piece::Value(Node::Bool(false))),
                    0xc3 => Ok(Piece::Value(Node::Bool(true))),
                    0xc4..=0xc6 if r.extended => {
                        let n = r.uint(1usize << (marker - 0xc4))?;
                        Ok(Piece::Value(r.binary(n)?))
                    }
                    0xc7..=0xc9 if r.extended => {
                        let n = r.uint(1usize << (marker - 0xc7))?;
                        Ok(Piece::Value(r.extension(n)?))
                    }
                    0xd4..=0xd8 if r.extended => {
                        Ok(Piece::Value(r.extension(1u64 << (marker - 0xd4))?))
                    }
                    0xca..=0xcb if r.extended => {
                        let size = 4usize << (marker - 0xca);
                        Ok(Piece::Value(Node::Bits(size as u8, r.uint(size)?)))
                    }
                    0xca => Ok(Piece::Value(finite(
                        f32::from_bits(r.uint(4)? as u32) as f64
                    )?)),
                    0xcb => Ok(Piece::Value(finite(f64::from_bits(r.uint(8)?))?)),
                    0xcc..=0xcf => {
                        let n = r.uint(1usize << (marker - 0xcc))?;
                        Ok(Piece::Value(r.integer(i128::from(n))?))
                    }
                    0xd0 => Ok(Piece::Value(Node::Int(r.uint(1)? as i8 as i64))),
                    0xd1 => Ok(Piece::Value(Node::Int(r.uint(2)? as i16 as i64))),
                    0xd2 => Ok(Piece::Value(Node::Int(r.uint(4)? as i32 as i64))),
                    0xd3 => Ok(Piece::Value(Node::Int(r.uint(8)? as i64))),
                    0xd9..=0xdb => {
                        let n = r.uint(1usize << (marker - 0xd9))?;
                        Ok(Piece::Value(r.string(n)?))
                    }
                    0xdc..=0xdf => {
                        let n = r.uint(if marker & 1 == 0 { 2 } else { 4 })?;
                        container(r, n, marker >= 0xde)
                    }
                    _ => Err("unsupported MessagePack type".into()),
                },
            }
        }
        let mut frames: Vec<Frame> = Vec::new();
        let mut completed: Option<Node> = None;
        loop {
            if let Some(node) = completed.take() {
                if let Some(frame) = frames.last_mut() {
                    if matches!(frame.kind, Kind::Map | Kind::Pairs) && frame.values.len() % 2 == 0
                    {
                        match frame.kind {
                            Kind::Map => {
                                let Node::Text(ref name) = node else {
                                    return Err("data format map key must be text".into());
                                };
                                if !frame.keys.insert(name.as_bytes().to_vec()) {
                                    return Err("duplicate data format key".into());
                                }
                            }
                            Kind::Pairs => {
                                check_key(&node, format, &mut frame.keys)?;
                            }
                            _ => {}
                        }
                    }
                    frame.values.push(node);
                } else {
                    return Ok(node);
                }
            }
            if let Some(frame) = frames.last() {
                let definite_end = frame
                    .remaining
                    .is_some_and(|length| length == frame.values.len());
                let indefinite_end =
                    frame.remaining.is_none() && self.raw.get(self.pos) == Some(&0xff);
                if definite_end || indefinite_end {
                    if indefinite_end {
                        self.pos += 1;
                    }
                    let frame = frames.pop().expect("open data format frame");
                    if matches!(frame.kind, Kind::Map | Kind::Pairs) && frame.values.len() % 2 != 0
                    {
                        return Err("invalid data format map pair".into());
                    }
                    completed = Some(match frame.kind {
                        Kind::Array => Node::Array(frame.values),
                        Kind::Map => {
                            let mut values = frame.values.into_iter();
                            let mut pairs = Vec::new();
                            while let Some(Node::Text(key)) = values.next() {
                                pairs.push((key, values.next().ok_or("invalid data format map")?));
                            }
                            Node::Map(pairs)
                        }
                        Kind::Pairs => {
                            let mut values = frame.values.into_iter();
                            let mut pairs = Vec::new();
                            while let Some(key) = values.next() {
                                pairs.push((key, values.next().ok_or("invalid data format map")?));
                            }
                            Node::Pairs(pairs)
                        }
                        Kind::Tag(tag) => Node::Tag(
                            tag,
                            Box::new(frame.values.into_iter().next().ok_or("invalid CBOR tag")?),
                        ),
                    });
                    continue;
                }
            }
            match parse_item(self, format)? {
                Piece::Value(value) => completed = Some(value),
                Piece::Open(kind, remaining) => frames.push(Frame {
                    kind,
                    remaining,
                    values: Vec::new(),
                    keys: BTreeSet::new(),
                }),
            }
        }
    }
}

fn push(out: &mut Vec<u8>, raw: &[u8]) -> Result<()> {
    if out.len().saturating_add(raw.len()) > crate::data::MAX_COLLECTION {
        return Err("data format output limit".into());
    }
    out.extend_from_slice(raw);
    Ok(())
}
fn cbor_head(out: &mut Vec<u8>, major: u8, n: u64) -> Result<()> {
    let (info, size) = match n {
        0..=23 => (n as u8, 0),
        24..=255 => (24, 1),
        256..=65535 => (25, 2),
        65536..=4294967295 => (26, 4),
        _ => (27, 8),
    };
    push(out, &[(major << 5) | info])?;
    push(out, &n.to_be_bytes()[8 - size..])
}
fn mp_len(out: &mut Vec<u8>, n: usize, kind: u8) -> Result<()> {
    // All lengths are below 65536 by construction; use the 16-bit form when needed.
    let (fixed, max, extended) = match kind {
        0 => (0xa0, 31, 0xda),
        1 => (0x90, 15, 0xdc),
        _ => (0x80, 15, 0xde),
    };
    if n <= max {
        push(out, &[fixed | n as u8])
    } else if kind == 0 && n <= 255 {
        push(out, &[0xd9, n as u8])
    } else {
        push(out, &[extended])?;
        push(out, &(n as u16).to_be_bytes())
    }
}
fn text_write(s: &str, format: Format, out: &mut Vec<u8>) -> Result<()> {
    match format {
        Format::Cbor => cbor_head(out, 3, s.len() as u64)?,
        Format::MessagePack => mp_len(out, s.len(), 0)?,
    }
    push(out, s.as_bytes())
}
fn write(n: &Node, format: Format, out: &mut Vec<u8>) -> Result<()> {
    enum Step<'a> {
        Visit(&'a Node),
        Key(&'a str),
    }
    let mut pending = vec![Step::Visit(n)];
    while let Some(step) = pending.pop() {
        let node = match step {
            Step::Key(key) => {
                text_write(key, format, out)?;
                continue;
            }
            Step::Visit(node) => node,
        };
        match node {
            Node::Null => push(
                out,
                &[match format {
                    Format::Cbor => 0xf6,
                    Format::MessagePack => 0xc0,
                }],
            )?,
            Node::Bool(v) => push(
                out,
                &[match format {
                    Format::Cbor => 0xf4 + u8::from(*v),
                    Format::MessagePack => 0xc2 + u8::from(*v),
                }],
            )?,
            Node::Int(v) => match format {
                Format::Cbor if *v >= 0 => cbor_head(out, 0, *v as u64)?,
                Format::Cbor => cbor_head(out, 1, (-1 - *v) as u64)?,
                Format::MessagePack if (-32..=127).contains(v) => push(out, &[*v as u8])?,
                Format::MessagePack => {
                    let (marker, size) = if *v >= 0 {
                        if *v <= 255 {
                            (0xcc, 1)
                        } else if *v <= 65535 {
                            (0xcd, 2)
                        } else if *v <= u32::MAX as i64 {
                            (0xce, 4)
                        } else {
                            (0xcf, 8)
                        }
                    } else if *v >= i8::MIN as i64 {
                        (0xd0, 1)
                    } else if *v >= i16::MIN as i64 {
                        (0xd1, 2)
                    } else if *v >= i32::MIN as i64 {
                        (0xd2, 4)
                    } else {
                        (0xd3, 8)
                    };
                    push(out, &[marker])?;
                    push(out, &v.to_be_bytes()[8 - size..])?;
                }
            },
            Node::Float(v) => {
                push(
                    out,
                    &[match format {
                        Format::Cbor => 0xfb,
                        Format::MessagePack => 0xcb,
                    }],
                )?;
                push(out, &v.to_bits().to_be_bytes())?;
            }
            Node::Text(s) => text_write(s, format, out)?,
            Node::Wide(v) => match format {
                Format::Cbor if *v >= 0 => {
                    cbor_head(out, 0, u64::try_from(*v).map_err(|_| "integer range")?)?
                }
                Format::Cbor => {
                    cbor_head(out, 1, u64::try_from(-1 - *v).map_err(|_| "integer range")?)?
                }
                Format::MessagePack => {
                    let n = u64::try_from(*v).map_err(|_| "integer range")?;
                    push(out, &[0xcf])?;
                    push(out, &n.to_be_bytes())?;
                }
            },
            Node::Bits(size, bits) => {
                let marker = match (format, *size) {
                    (Format::Cbor, 2) => 0xf9,
                    (Format::Cbor, 4) => 0xfa,
                    (Format::Cbor, 8) => 0xfb,
                    (Format::MessagePack, 4) => 0xca,
                    (Format::MessagePack, 8) => 0xcb,
                    _ => return Err("unsupported float width".into()),
                };
                push(out, &[marker])?;
                push(out, &bits.to_be_bytes()[8 - usize::from(*size)..])?;
            }
            Node::Binary(raw) => write_bytes(raw, format, out)?,
            Node::Tag(tag, value) if matches!(format, Format::Cbor) => {
                cbor_head(out, 6, *tag)?;
                pending.push(Step::Visit(value));
            }
            Node::Simple(v) if matches!(format, Format::Cbor) => match v {
                0..=19 | 23 => push(out, &[0xe0 | *v])?,
                32..=255 => push(out, &[0xf8, *v])?,
                _ => return Err("unsupported CBOR simple value".into()),
            },
            Node::Extension(kind, raw) if matches!(format, Format::MessagePack) => {
                write_extension(*kind, raw, out)?;
            }
            Node::Pairs(items) => {
                match format {
                    Format::Cbor => cbor_head(out, 5, items.len() as u64)?,
                    Format::MessagePack => mp_len(out, items.len(), 2)?,
                }
                for (key, value) in items.iter().rev() {
                    pending.push(Step::Visit(value));
                    pending.push(Step::Visit(key));
                }
            }
            Node::Array(items) => {
                match format {
                    Format::Cbor => cbor_head(out, 4, items.len() as u64)?,
                    Format::MessagePack => mp_len(out, items.len(), 1)?,
                }
                for value in items.iter().rev() {
                    pending.push(Step::Visit(value));
                }
            }
            Node::Map(items) => {
                match format {
                    Format::Cbor => cbor_head(out, 5, items.len() as u64)?,
                    Format::MessagePack => mp_len(out, items.len(), 2)?,
                }
                for (key, value) in items.iter().rev() {
                    pending.push(Step::Visit(value));
                    pending.push(Step::Key(key));
                }
            }
            Node::Tag(..) | Node::Simple(..) | Node::Extension(..) => {
                return Err("data type not supported by format".into());
            }
        }
    }
    Ok(())
}

// Validate JSON text adapters without a separate byte, node, or nesting cap.
// A heap-backed worklist preserves duplicate-key and numeric validation.
pub(super) fn validate_profile(json: &str) -> Result<()> {
    if json.len() > crate::MAX_TEXT {
        return Err("data format input limit".into());
    }
    enum Next {
        Value,
        Array(usize),
        Object(BTreeSet<String>),
    }
    let mut p = super::extra::parser(json);
    let mut pending = vec![Next::Value];
    while let Some(step) = pending.pop() {
        p.ws();
        match step {
            Next::Value => match p.s.get(p.p).copied() {
                Some(b'n') => p.literal(b"null")?,
                Some(b't') => p.literal(b"true")?,
                Some(b'f') => p.literal(b"false")?,
                Some(b'"') => {
                    p.string()?;
                }
                Some(b'-' | b'0'..=b'9') => {
                    let start = p.p;
                    p.number()?;
                    let raw =
                        std::str::from_utf8(&p.s[start..p.p]).map_err(|_| "invalid JSON number")?;
                    if raw.contains(['.', 'e', 'E']) {
                        let n: f64 = raw.parse().map_err(|_| "invalid JSON number")?;
                        if !n.is_finite() {
                            return Err("non-finite data format number".into());
                        }
                    } else {
                        raw.parse::<i64>().map_err(|_| "integer outside i64")?;
                    }
                }
                Some(b'[') => {
                    p.p += 1;
                    pending.push(Next::Array(0));
                }
                Some(b'{') => {
                    p.p += 1;
                    pending.push(Next::Object(BTreeSet::new()));
                }
                _ => return Err("invalid JSON value".into()),
            },
            Next::Array(n) => {
                if p.take(b']') {
                    continue;
                }
                if n != 0 {
                    p.expect(b',')?;
                }
                if n >= crate::data::MAX_COLLECTION {
                    return Err("JSON collection limit".into());
                }
                pending.push(Next::Array(n + 1));
                pending.push(Next::Value);
            }
            Next::Object(mut keys) => {
                if p.take(b'}') {
                    continue;
                }
                if !keys.is_empty() {
                    p.expect(b',')?;
                }
                p.ws();
                let key = p.string()?;
                if !keys.insert(key) {
                    return Err("duplicate data format key".into());
                }
                if keys.len() > crate::data::MAX_COLLECTION {
                    return Err("JSON collection limit".into());
                }
                p.ws();
                p.expect(b':')?;
                pending.push(Next::Object(keys));
                pending.push(Next::Value);
            }
        }
    }
    p.ws();
    if p.p != p.s.len() {
        return Err("trailing JSON data".into());
    }
    Ok(())
}

fn parse_json(json: &str) -> Result<Node> {
    if json.len() > crate::MAX_TEXT {
        return Err("data format input limit".into());
    }
    let mut p = super::extra::parser(json);
    let node = json_read(&mut p)?;
    p.ws();
    if p.p != p.s.len() {
        return Err("trailing JSON data".into());
    }
    Ok(node)
}

pub(super) fn encode(json: &str, format: Format) -> Result<Vec<u8>> {
    let node = parse_json(json)?;
    let mut out = Vec::new();
    write(&node, format, &mut out)?;
    // Encode and decode use the same binary input ceiling.
    if out.len() > MAX_INPUT {
        return Err("data format output limit".into());
    }
    Ok(out)
}

pub(super) fn decode(raw: &[u8], format: Format) -> Result<String> {
    if raw.len() > MAX_INPUT {
        return Err("data format input limit".into());
    }
    let mut reader = Reader {
        raw,
        pos: 0,
        extended: false,
    };
    let node = reader.read(format)?;
    if reader.pos != raw.len() {
        return Err("trailing data format bytes".into());
    }
    let mut out = String::new();
    json_write(&node, &mut out)?;
    Ok(out)
}

// Separate typed byte APIs preserve the existing JSON interchange contract.
pub(super) fn encode_bytes(raw: &[u8], format: Format) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    write_bytes(raw, format, &mut out)?;
    Ok(out)
}

fn write_bytes(raw: &[u8], format: Format, out: &mut Vec<u8>) -> Result<()> {
    if raw.len() > MAX_INPUT {
        return Err("binary input limit".into());
    }
    match format {
        Format::Cbor => cbor_head(out, 2, raw.len() as u64)?,
        Format::MessagePack => {
            if raw.len() <= 255 {
                push(out, &[0xc4, raw.len() as u8])?;
            } else {
                push(out, &[0xc5])?;
                push(out, &(raw.len() as u16).to_be_bytes())?;
            }
        }
    }
    push(out, raw)
}

pub(super) fn decode_bytes(raw: &[u8], format: Format) -> Result<Vec<u8>> {
    if raw.len() > MAX_INPUT {
        return Err("data format input limit".into());
    }
    let mut r = Reader {
        raw,
        pos: 0,
        extended: false,
    };
    let marker = r.uint(1)? as u8;
    let n = match format {
        Format::Cbor if marker >> 5 == 2 => r.cbor_arg(marker & 31)?,
        Format::MessagePack if (0xc4..=0xc6).contains(&marker) => {
            r.uint(1usize << (marker - 0xc4))?
        }
        _ => return Err("expected binary data item".into()),
    };
    let n = r.len(n)?;
    let out = r.take(n)?.to_vec();
    if r.pos != raw.len() {
        return Err("trailing data format bytes".into());
    }
    Ok(out)
}

pub(super) fn cbor_tag_encode(tag: i64, json: &str) -> Result<Vec<u8>> {
    let tag = u64::try_from(tag).map_err(|_| "negative CBOR tag")?;
    let mut out = Vec::new();
    cbor_head(&mut out, 6, tag)?;
    push(&mut out, &encode(json, Format::Cbor)?)?;
    if out.len() > MAX_INPUT {
        return Err("data format output limit".into());
    }
    Ok(out)
}

pub(super) fn cbor_tag_decode(raw: &[u8]) -> Result<(i64, String)> {
    if raw.len() > MAX_INPUT {
        return Err("data format input limit".into());
    }
    let mut r = Reader {
        raw,
        pos: 0,
        extended: false,
    };
    let marker = r.uint(1)? as u8;
    if marker >> 5 != 6 {
        return Err("expected CBOR tag".into());
    }
    let tag = i64::try_from(r.cbor_arg(marker & 31)?).map_err(|_| "CBOR tag outside i64")?;
    Ok((tag, decode(&raw[r.pos..], Format::Cbor)?))
}

pub(super) fn mp_ext_encode(kind: i64, raw: &[u8]) -> Result<Vec<u8>> {
    let kind = i8::try_from(kind).map_err(|_| "extension type range")?;
    let mut out = Vec::new();
    write_extension(kind, raw, &mut out)?;
    Ok(out)
}

fn write_extension(kind: i8, raw: &[u8], out: &mut Vec<u8>) -> Result<()> {
    if raw.len() > MAX_INPUT {
        return Err("extension input limit".into());
    }
    match raw.len() {
        1 | 2 | 4 | 8 | 16 => push(out, &[0xd4 + raw.len().trailing_zeros() as u8])?,
        0..=255 => push(out, &[0xc7, raw.len() as u8])?,
        _ => {
            push(out, &[0xc8])?;
            push(out, &(raw.len() as u16).to_be_bytes())?;
        }
    }
    push(out, &[kind as u8])?;
    push(out, raw)
}

pub(super) fn mp_ext_decode(raw: &[u8]) -> Result<(i64, Vec<u8>)> {
    if raw.len() > MAX_INPUT {
        return Err("extension input limit".into());
    }
    let mut r = Reader {
        raw,
        pos: 0,
        extended: false,
    };
    let marker = r.uint(1)? as u8;
    let n = match marker {
        0xd4..=0xd8 => 1u64 << (marker - 0xd4),
        0xc7..=0xc9 => r.uint(1usize << (marker - 0xc7))?,
        _ => return Err("expected MessagePack extension".into()),
    };
    let kind = r.uint(1)? as i8 as i64;
    let n = r.len(n)?;
    let data = r.take(n)?.to_vec();
    if r.pos != raw.len() {
        return Err("trailing extension bytes".into());
    }
    Ok((kind, data))
}

pub(super) fn mp_timestamp_encode(sec: i64, ns: i64) -> Result<Vec<u8>> {
    if !(0..1_000_000_000).contains(&ns) {
        return Err("invalid timestamp nanoseconds".into());
    }
    let data = if ns == 0 && (0..=u32::MAX as i64).contains(&sec) {
        (sec as u32).to_be_bytes().to_vec()
    } else if (0..(1i64 << 34)).contains(&sec) {
        (((ns as u64) << 34) | sec as u64).to_be_bytes().to_vec()
    } else {
        let mut data = (ns as u32).to_be_bytes().to_vec();
        data.extend_from_slice(&sec.to_be_bytes());
        data
    };
    mp_ext_encode(-1, &data)
}

pub(super) fn mp_timestamp_decode(raw: &[u8]) -> Result<Vec<i64>> {
    let (kind, data) = mp_ext_decode(raw)?;
    if kind != -1 {
        return Err("expected timestamp extension".into());
    }
    timestamp_parts(&data)
}

fn timestamp_parts(data: &[u8]) -> Result<Vec<i64>> {
    let mut r = Reader {
        raw: data,
        pos: 0,
        extended: false,
    };
    let (sec, ns) = match data.len() {
        4 => (r.uint(4)? as i64, 0),
        8 => {
            let n = r.uint(8)?;
            ((n & ((1u64 << 34) - 1)) as i64, (n >> 34) as i64)
        }
        12 => {
            let ns = r.uint(4)? as i64;
            (r.uint(8)? as i64, ns)
        }
        _ => return Err("invalid timestamp extension size".into()),
    };
    if !(0..1_000_000_000).contains(&ns) {
        return Err("invalid timestamp nanoseconds".into());
    }
    Ok(vec![sec, ns])
}

fn normalized_extension(kind: i8, data: Vec<u8>) -> Result<Node> {
    if kind == -1 {
        let parts = timestamp_parts(&data)?;
        let wire = mp_timestamp_encode(parts[0], parts[1])?;
        let (_, canonical) = mp_ext_decode(&wire)?;
        Ok(Node::Extension(kind, canonical))
    } else {
        Ok(Node::Extension(kind, data))
    }
}

// Key fingerprints normalize integer widths, nested map order, float widths,
// signed zero and NaNs without changing the original tree or its wire encoding.
// This deliberately rejects ambiguous numeric keys rather than overwriting them.
fn key_write(node: &Node, format: Format, out: &mut Vec<u8>) -> Result<()> {
    enum Step<'a> {
        Visit(&'a Node),
        Array(usize),
        Pairs(usize),
        Tag(u64),
    }
    let mut pending = vec![Step::Visit(node)];
    let mut results: Vec<Vec<u8>> = Vec::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Visit(Node::Bits(size, bits)) => {
                let value = match size {
                    2 => half_float(*bits as u16),
                    4 => f32::from_bits(*bits as u32) as f64,
                    8 => f64::from_bits(*bits),
                    _ => return Err("unsupported float width".into()),
                };
                let normalized = if value.is_nan() {
                    0x7ff8_0000_0000_0000
                } else if value == 0.0 {
                    0
                } else {
                    value.to_bits()
                };
                let mut bytes = Vec::new();
                write(&Node::Bits(8, normalized), format, &mut bytes)?;
                results.push(bytes);
            }
            Step::Visit(Node::Array(items)) => {
                pending.push(Step::Array(items.len()));
                for item in items.iter().rev() {
                    pending.push(Step::Visit(item));
                }
            }
            Step::Visit(Node::Pairs(items)) => {
                pending.push(Step::Pairs(items.len()));
                for (key, value) in items.iter().rev() {
                    pending.push(Step::Visit(value));
                    pending.push(Step::Visit(key));
                }
            }
            Step::Visit(Node::Tag(tag, value)) => {
                pending.push(Step::Tag(*tag));
                pending.push(Step::Visit(value));
            }
            Step::Visit(node) => {
                let mut bytes = Vec::new();
                write(node, format, &mut bytes)?;
                results.push(bytes);
            }
            Step::Array(count) => {
                let start = results
                    .len()
                    .checked_sub(count)
                    .ok_or("invalid data format array")?;
                let parts = results.split_off(start);
                let mut bytes = Vec::new();
                match format {
                    Format::Cbor => cbor_head(&mut bytes, 4, count as u64)?,
                    Format::MessagePack => mp_len(&mut bytes, count, 1)?,
                }
                for part in parts {
                    push(&mut bytes, &part)?;
                }
                results.push(bytes);
            }
            Step::Pairs(count) => {
                let start = results
                    .len()
                    .checked_sub(count.saturating_mul(2))
                    .ok_or("invalid data format map")?;
                let mut parts = results.split_off(start).into_iter();
                let mut entries = Vec::new();
                while let Some(key) = parts.next() {
                    entries.push((key, parts.next().ok_or("invalid data format map")?));
                }
                entries.sort_unstable();
                let mut bytes = Vec::new();
                match format {
                    Format::Cbor => cbor_head(&mut bytes, 5, count as u64)?,
                    Format::MessagePack => mp_len(&mut bytes, count, 2)?,
                }
                for (key, value) in entries {
                    push(&mut bytes, &key)?;
                    push(&mut bytes, &value)?;
                }
                results.push(bytes);
            }
            Step::Tag(tag) => {
                let child = results.pop().ok_or("invalid CBOR tag")?;
                let mut bytes = Vec::new();
                cbor_head(&mut bytes, 6, tag)?;
                push(&mut bytes, &child)?;
                results.push(bytes);
            }
        }
    }
    let bytes = results.pop().ok_or("invalid data format key")?;
    push(out, &bytes)
}

fn check_key(key: &Node, format: Format, keys: &mut BTreeSet<Vec<u8>>) -> Result<()> {
    let mut encoded = Vec::new();
    key_write(key, format, &mut encoded)?;
    if !keys.insert(encoded) {
        return Err("duplicate data format key".into());
    }
    Ok(())
}

fn text_node(node: &Node) -> Result<&str> {
    match node {
        Node::Text(s) => Ok(s),
        _ => Err("expected typed string".into()),
    }
}
fn int_node(node: &Node) -> Result<i64> {
    match node {
        Node::Int(n) => Ok(*n),
        _ => Err("expected typed integer".into()),
    }
}
fn array_node(node: &Node) -> Result<&[Node]> {
    match node {
        Node::Array(v) => Ok(v),
        _ => Err("expected typed array".into()),
    }
}
fn decimal<T: std::str::FromStr + ToString>(node: &Node) -> Result<T> {
    let s = text_node(node)?;
    let n: T = s.parse().map_err(|_| "invalid typed decimal")?;
    if n.to_string() != s {
        return Err("noncanonical typed decimal".into());
    }
    Ok(n)
}

fn typed_read(node: &Node, format: Format) -> Result<Node> {
    enum Step<'a> {
        Visit(&'a Node),
        Tag(u64),
        Array(usize),
        Pairs(usize),
    }
    let mut pending = vec![Step::Visit(node)];
    let mut built = Vec::<Node>::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Visit(node) => {
                let fields = array_node(node)?;
                let Some((kind, args)) = fields.split_first() else {
                    return Err("missing type marker".into());
                };
                match (text_node(kind)?, args) {
                    ("null", []) => built.push(Node::Null),
                    ("bool", [Node::Bool(v)]) => built.push(Node::Bool(*v)),
                    ("int", [v]) => {
                        let n: i128 = decimal(v)?;
                        let min = if matches!(format, Format::Cbor) {
                            -1 - i128::from(u64::MAX)
                        } else {
                            i128::from(i64::MIN)
                        };
                        if !(min..=i128::from(u64::MAX)).contains(&n) {
                            return Err("integer range".into());
                        }
                        built.push(if let Ok(v) = i64::try_from(n) {
                            Node::Int(v)
                        } else {
                            Node::Wide(n)
                        });
                    }
                    (kind @ ("float16" | "float32" | "float64"), [v]) => {
                        let size = match kind {
                            "float16" => 2,
                            "float32" => 4,
                            _ => 8,
                        };
                        let bits: u64 = decimal(v)?;
                        if (size == 2 && !matches!(format, Format::Cbor))
                            || (size < 8 && bits >= (1u64 << (8 * size)))
                        {
                            return Err("float bit width".into());
                        }
                        built.push(Node::Bits(size, bits));
                    }
                    ("text", [v]) => built.push(Node::Text(text_node(v)?.to_owned())),
                    ("bytes", [v]) => {
                        built.push(Node::Binary(super::extra::b64_decode(text_node(v)?)?))
                    }
                    ("tag", [tag, value]) if matches!(format, Format::Cbor) => {
                        pending.push(Step::Tag(decimal(tag)?));
                        pending.push(Step::Visit(value));
                    }
                    ("simple", [v]) if matches!(format, Format::Cbor) => {
                        let n = u8::try_from(int_node(v)?).map_err(|_| "simple value range")?;
                        if !matches!(n, 0..=19 | 23 | 32..=255) {
                            return Err("unsupported CBOR simple value".into());
                        }
                        built.push(Node::Simple(n));
                    }
                    ("ext", [kind, v]) if matches!(format, Format::MessagePack) => {
                        let kind =
                            i8::try_from(int_node(kind)?).map_err(|_| "extension type range")?;
                        let data = super::extra::b64_decode(text_node(v)?)?;
                        built.push(normalized_extension(kind, data)?);
                    }
                    ("timestamp", [sec, ns]) if matches!(format, Format::MessagePack) => {
                        let raw = mp_timestamp_encode(decimal(sec)?, int_node(ns)?)?;
                        let (kind, data) = mp_ext_decode(&raw)?;
                        built.push(Node::Extension(kind as i8, data));
                    }
                    ("array", [items]) => {
                        let items = array_node(items)?;
                        pending.push(Step::Array(items.len()));
                        for item in items.iter().rev() {
                            pending.push(Step::Visit(item));
                        }
                    }
                    ("map", [items]) => {
                        let items = array_node(items)?;
                        pending.push(Step::Pairs(items.len()));
                        for pair in items.iter().rev() {
                            let [key, value] = array_node(pair)? else {
                                return Err("expected map pair".into());
                            };
                            pending.push(Step::Visit(value));
                            pending.push(Step::Visit(key));
                        }
                    }
                    _ => return Err("invalid typed data node".into()),
                }
            }
            Step::Tag(tag) => {
                let child = built.pop().ok_or("invalid typed tag")?;
                built.push(Node::Tag(tag, Box::new(child)));
            }
            Step::Array(count) => {
                let start = built
                    .len()
                    .checked_sub(count)
                    .ok_or("invalid typed array")?;
                let children = built.split_off(start);
                built.push(Node::Array(children));
            }
            Step::Pairs(count) => {
                let start = built
                    .len()
                    .checked_sub(count.saturating_mul(2))
                    .ok_or("invalid typed map")?;
                let mut children = built.split_off(start).into_iter();
                let mut items = Vec::new();
                let mut keys = BTreeSet::new();
                while let Some(key) = children.next() {
                    check_key(&key, format, &mut keys)?;
                    items.push((key, children.next().ok_or("invalid typed map")?));
                }
                built.push(Node::Pairs(items));
            }
        }
    }
    built.pop().ok_or_else(|| "invalid typed data node".into())
}

fn typed_write(node: &Node, out: &mut String) -> Result<()> {
    enum Step<'a> {
        Visit(&'a Node),
        Text(String),
    }
    let mut pending = vec![Step::Visit(node)];
    while let Some(step) = pending.pop() {
        match step {
            Step::Text(text) => json_push(out, &text)?,
            Step::Visit(Node::Null) => json_push(out, "[\"null\"]")?,
            Step::Visit(Node::Bool(v)) => json_push(
                out,
                if *v {
                    "[\"bool\",true]"
                } else {
                    "[\"bool\",false]"
                },
            )?,
            Step::Visit(Node::Int(v)) => json_push(out, &format!("[\"int\",\"{v}\"]"))?,
            Step::Visit(Node::Wide(v)) => json_push(out, &format!("[\"int\",\"{v}\"]"))?,
            Step::Visit(Node::Bits(size, bits)) => {
                json_push(out, &format!("[\"float{}\",\"{bits}\"]", size * 8))?
            }
            Step::Visit(Node::Text(s)) => {
                json_push(out, "[\"text\",")?;
                json_push(out, &super::extra::quote_json(s)?)?;
                json_push(out, "]")?;
            }
            Step::Visit(Node::Binary(raw)) => json_push(
                out,
                &format!("[\"bytes\",\"{}\"]", super::extra::b64_encode(raw)?),
            )?,
            Step::Visit(Node::Tag(tag, value)) => {
                json_push(out, &format!("[\"tag\",\"{tag}\","))?;
                pending.push(Step::Text("]".into()));
                pending.push(Step::Visit(value));
            }
            Step::Visit(Node::Simple(v)) => json_push(out, &format!("[\"simple\",{v}]"))?,
            Step::Visit(Node::Extension(-1, raw)) => {
                let parts = timestamp_parts(raw)?;
                json_push(
                    out,
                    &format!("[\"timestamp\",\"{}\",{}]", parts[0], parts[1]),
                )?;
            }
            Step::Visit(Node::Extension(kind, raw)) => {
                json_push(
                    out,
                    &format!("[\"ext\",{kind},\"{}\"]", super::extra::b64_encode(raw)?),
                )?;
            }
            Step::Visit(Node::Array(items)) => {
                json_push(out, "[\"array\",[")?;
                pending.push(Step::Text("]]".into()));
                for (i, item) in items.iter().enumerate().rev() {
                    pending.push(Step::Visit(item));
                    if i != 0 {
                        pending.push(Step::Text(",".into()));
                    }
                }
            }
            Step::Visit(Node::Pairs(items)) => {
                json_push(out, "[\"map\",[")?;
                pending.push(Step::Text("]]".into()));
                for (i, (key, value)) in items.iter().enumerate().rev() {
                    pending.push(Step::Text("]".into()));
                    pending.push(Step::Visit(value));
                    pending.push(Step::Text(",".into()));
                    pending.push(Step::Visit(key));
                    pending.push(Step::Text("[".into()));
                    if i != 0 {
                        pending.push(Step::Text(",".into()));
                    }
                }
            }
            Step::Visit(_) => return Err("unexpected untyped data node".into()),
        }
    }
    Ok(())
}

pub(super) fn encode_typed(json: &str, format: Format) -> Result<Vec<u8>> {
    if json.len() > crate::MAX_TEXT {
        return Err("typed data input limit".into());
    }
    let mut p = super::extra::parser(json);
    let tree = json_read(&mut p)?;
    p.ws();
    if p.p != p.s.len() {
        return Err("trailing JSON data".into());
    }
    let node = typed_read(&tree, format)?;
    let mut out = Vec::new();
    write(&node, format, &mut out)?;
    if out.len() > MAX_INPUT {
        return Err("data format output limit".into());
    }
    Ok(out)
}

pub(super) fn decode_typed(raw: &[u8], format: Format) -> Result<String> {
    if raw.len() > MAX_INPUT {
        return Err("data format input limit".into());
    }
    let mut reader = Reader {
        raw,
        pos: 0,
        extended: true,
    };
    let node = reader.read(format)?;
    if reader.pos != raw.len() {
        return Err("trailing data format bytes".into());
    }
    let mut out = String::new();
    typed_write(&node, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod json_profile_tests {
    use super::validate_profile;

    #[test]
    fn accepts_json_beyond_old_profile_limits() {
        let large = format!("{{\"text\":\"{}\"}}", "x".repeat(9000));
        assert!(validate_profile(&large).is_ok());
        let nodes = format!("[{}]", vec!["0"; 1100].join(","));
        assert!(validate_profile(&nodes).is_ok());
        let deep = format!("{}0{}", "[".repeat(64), "]".repeat(64));
        assert!(validate_profile(&deep).is_ok());
    }

    #[test]
    fn nested_cbor_and_messagepack_beyond_former_depth() {
        let nested = format!("{}0{}", "[".repeat(48), "]".repeat(48));
        for format in [super::Format::Cbor, super::Format::MessagePack] {
            let binary = super::encode(&nested, format).unwrap();
            assert_eq!(super::decode(&binary, format).unwrap(), nested);
        }
        let typed = format!(
            "{}[\"int\",\"1\"]{}",
            "[\"tag\",\"3\",".repeat(32),
            "]".repeat(32)
        );
        let binary = super::encode_typed(&typed, super::Format::Cbor).unwrap();
        assert_eq!(
            super::decode_typed(&binary, super::Format::Cbor).unwrap(),
            typed
        );
    }

    #[test]
    fn profile_still_rejects_ambiguous_or_invalid_json() {
        for s in [
            r#"{"a":1,"a":2}"#,
            "[1,]",
            "{\"a\":}",
            "[1 2]",
            "1e9999",
            "true false",
        ] {
            assert!(validate_profile(s).is_err(), "accepted invalid JSON: {s}");
        }
    }
}
