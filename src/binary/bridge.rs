//! NBP v1: framed, little-endian messages independent of NXBC module tables.
use super::{uint, Reader, Writer};
use crate::{Id, ReferenceType, Result, Signature, Type, Value};
use std::io::{Read, Write};

pub const VERSION: u16 = 1;
pub use crate::limits::{
    NBP_ARGUMENT_COUNT as MAX_ARGUMENTS, NBP_CONTRACT_COUNT as MAX_CONTRACTS,
    NBP_PAYLOAD_BUDGET as MAX_PAYLOAD,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contract {
    pub id: Id,
    pub name: String,
    pub asynchronous: bool,
    pub signature: Signature,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Configuration {
    pub functions: Vec<Contract>,
    pub callbacks: Vec<Contract>,
}

impl Configuration {
    pub fn validate(&self) -> Result<()> {
        if self.functions.len().saturating_add(self.callbacks.len()) > MAX_CONTRACTS {
            return Err("NBP contract limit".into());
        }
        for contracts in [&self.functions, &self.callbacks] {
            let mut ids = std::collections::BTreeSet::new();
            let mut names = std::collections::BTreeSet::new();
            for c in contracts {
                if !crate::valid_name(&c.name) || !ids.insert(c.id) || !names.insert(&c.name) {
                    return Err("invalid or duplicate NBP contract".into());
                }
                if c.signature.args.len() > MAX_ARGUMENTS {
                    return Err("NBP argument limit".into());
                }
                for ty in c.signature.args.iter().chain(c.signature.result.iter()) {
                    ty.validate()?;
                }
            }
        }
        Ok(())
    }
}

/// Wire-only reference handles are never runtime Values or arena identities.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireValue {
    Plain(Value),
    Reference {
        ty: ReferenceType,
        handle: Option<usize>,
    },
    Aggregate(WireAggregate),
}

/// Validated wire-only aggregate. The body uses the ordinary Nexa value layout,
/// except that reference leaves carry NBP handles instead of VM identities.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireAggregate {
    ty: Type,
    body: Vec<u8>,
    logical_size: usize,
}
impl WireAggregate {
    pub fn ty(&self) -> &Type {
        &self.ty
    }
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    pub fn new(ty: Type, body: Vec<u8>) -> Result<Self> {
        ty.validate()?;
        if !ty.contains_reference() || matches!(&ty, Type::Reference(_)) || body.len() > MAX_PAYLOAD
        {
            return Err("invalid NBP reference aggregate".into());
        }
        let mut r = Reader::descriptor(&body);
        let value = read_aggregate_body(&mut r, &ty, |reference, _| {
            Ok(Value::NullReference(reference.clone()))
        })?;
        if r.pos != body.len() {
            return Err("trailing NBP aggregate bytes".into());
        }
        Ok(Self {
            ty,
            logical_size: value.logical_size(),
            body,
        })
    }

    pub(crate) fn from_value(
        value: &Value,
        mut grant: impl FnMut(&Value) -> Result<Option<usize>>,
    ) -> Result<Self> {
        value.validate()?;
        let ty = value.ty();
        let logical_size = value.logical_size();
        if !ty.contains_reference()
            || matches!(&ty, Type::Reference(_))
            || logical_size > MAX_PAYLOAD
        {
            return Err("invalid NBP reference aggregate".into());
        }
        let mut w = Writer::descriptor(Vec::new());
        w.value_body_with(value, |w, v| write_handle(w, grant(v)?))?;
        if w.0.len() > MAX_PAYLOAD {
            return Err("NBP payload limit".into());
        }
        Ok(Self {
            ty,
            body: w.0,
            logical_size,
        })
    }

    pub(crate) fn resolve_with_storage_budget(
        &self,
        remaining: &mut usize,
        resolve: impl FnMut(&ReferenceType, Option<usize>) -> Result<Value>,
    ) -> Result<Value> {
        let mut r = Reader::descriptor(&self.body);
        let available = (*remaining).min(MAX_PAYLOAD);
        r.expanded = available;
        let value = read_aggregate_body(&mut r, &self.ty, resolve)?;
        if r.pos != self.body.len() {
            return Err("trailing NBP aggregate bytes".into());
        }
        *remaining -= available - r.expanded;
        Ok(value)
    }
}

fn read_handle(r: &mut Reader<'_>) -> Result<Option<usize>> {
    if !r.boolean()? {
        return Ok(None);
    }
    let handle = r.index()?;
    if handle == 0 {
        return Err("invalid NBP handle".into());
    }
    Ok(Some(handle))
}
fn write_handle(w: &mut Writer, handle: Option<usize>) -> Result<()> {
    if handle == Some(0) {
        return Err("invalid NBP handle".into());
    }
    w.byte(handle.is_some() as u8);
    if let Some(handle) = handle {
        w.index(handle);
    }
    Ok(())
}
fn read_aggregate_body(
    r: &mut Reader<'_>,
    ty: &Type,
    mut resolve: impl FnMut(&ReferenceType, Option<usize>) -> Result<Value>,
) -> Result<Value> {
    r.expanded = r.expanded.min(MAX_PAYLOAD);
    let value = r.value_body_with(ty, MAX_PAYLOAD / 64, |r, reference| {
        resolve(reference, read_handle(r)?)
    })?;
    value.validate()?;
    if value.ty() != *ty || value.logical_size() > MAX_PAYLOAD {
        return Err("NBP aggregate type or size limit".into());
    }
    Ok(value)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Hello,
    Config(Configuration),
    Call {
        function: Id,
        args: Vec<Value>,
    },
    Return(Option<Value>),
    Callback {
        parent: usize,
        function: Id,
        args: Vec<Value>,
    },
    CallbackReturn(Option<Value>),
    Error(String),
    Cancel,
    /// Release a previously granted, call-scoped opaque handle.
    Release(usize),
    Close,
    // Same message tags and layouts; these forms contain at least one reference-bearing type.
    CallWithReferences {
        function: Id,
        args: Vec<WireValue>,
    },
    ReturnReference(WireValue),
    CallbackWithReferences {
        parent: usize,
        function: Id,
        args: Vec<WireValue>,
    },
    CallbackReturnReference(WireValue),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Zero for control messages; odd host calls, even peer callbacks.
    pub id: usize,
    pub message: Message,
}

fn text(w: &mut Writer, s: &str) -> Result<()> {
    if s.len() > crate::limits::NBP_TEXT {
        return Err("NBP text limit".into());
    }
    w.index(s.len());
    w.0.extend_from_slice(s.as_bytes());
    Ok(())
}
fn read_text(r: &mut Reader<'_>) -> Result<String> {
    let n = r.index()?;
    if n > crate::limits::NBP_TEXT {
        return Err("NBP text limit".into());
    }
    Ok(std::str::from_utf8(r.take(n)?)
        .map_err(|_| "invalid NBP UTF-8")?
        .to_owned())
}
fn value(w: &mut Writer, v: &Value) -> Result<()> {
    v.validate()?;
    if v.ty().contains_reference() {
        return Err("NBP reference transfer not supported".into());
    }
    if v.logical_size() > MAX_PAYLOAD {
        return Err("NBP value limit".into());
    }
    w.val(v)?;
    if w.0.len() > MAX_PAYLOAD {
        return Err("NBP payload limit".into());
    }
    Ok(())
}
fn read_wire_value(r: &mut Reader<'_>) -> Result<WireValue> {
    let ty = r.ty()?;
    if let Type::Reference(reference) = ty {
        return Ok(WireValue::Reference {
            ty: reference,
            handle: read_handle(r)?,
        });
    }
    if ty.contains_reference() {
        let start = r.pos;
        let value = read_aggregate_body(r, &ty, |reference, _| {
            Ok(Value::NullReference(reference.clone()))
        })?;
        return Ok(WireValue::Aggregate(WireAggregate {
            ty,
            body: r.bytes[start..r.pos].to_vec(),
            logical_size: value.logical_size(),
        }));
    }
    let v = r.value_body(&ty)?;
    v.validate()?;
    if v.logical_size() > MAX_PAYLOAD {
        return Err("NBP value limit".into());
    }
    Ok(WireValue::Plain(v))
}
fn wire_value(w: &mut Writer, v: &WireValue) -> Result<()> {
    match v {
        WireValue::Plain(v) => value(w, v),
        WireValue::Reference { ty, handle } => {
            let ty = Type::Reference(ty.clone());
            ty.validate()?;
            w.ty(&ty);
            write_handle(w, *handle)?;
            if w.0.len() > MAX_PAYLOAD {
                return Err("NBP payload limit".into());
            }
            Ok(())
        }
        WireValue::Aggregate(v) => {
            w.ty(&v.ty);
            w.0.extend_from_slice(&v.body);
            if w.0.len() > MAX_PAYLOAD {
                return Err("NBP payload limit".into());
            }
            Ok(())
        }
    }
}
fn args(w: &mut Writer, values: &[Value]) -> Result<()> {
    if values.len() > MAX_ARGUMENTS {
        return Err("NBP argument limit".into());
    }
    if values
        .iter()
        .fold(0usize, |n, v| n.saturating_add(v.logical_size()))
        > MAX_PAYLOAD
    {
        return Err("NBP argument memory limit".into());
    }
    w.index(values.len());
    for v in values {
        value(w, v)?;
    }
    Ok(())
}
fn wire_size(v: &WireValue) -> usize {
    match v {
        WireValue::Plain(v) => v.logical_size(),
        WireValue::Reference { .. } => 64,
        WireValue::Aggregate(v) => v.logical_size,
    }
}
fn wire_args(w: &mut Writer, values: &[WireValue]) -> Result<()> {
    if values.len() > MAX_ARGUMENTS {
        return Err("NBP argument limit".into());
    }
    if !values
        .iter()
        .any(|v| matches!(v, WireValue::Reference { .. } | WireValue::Aggregate(_)))
    {
        return Err("NBP reference form requires a reference".into());
    }
    if values
        .iter()
        .fold(0usize, |n, v| n.saturating_add(wire_size(v)))
        > MAX_PAYLOAD
    {
        return Err("NBP argument memory limit".into());
    }
    w.index(values.len());
    for v in values {
        wire_value(w, v)?;
    }
    Ok(())
}
fn read_args(r: &mut Reader<'_>) -> Result<Vec<WireValue>> {
    let n = r.index()?;
    if n > MAX_ARGUMENTS {
        return Err("NBP argument limit".into());
    }
    let mut total = 0usize;
    (0..n)
        .map(|_| {
            let v = read_wire_value(r)?;
            total = total.saturating_add(wire_size(&v));
            if total > MAX_PAYLOAD {
                return Err("NBP argument memory limit".into());
            }
            Ok(v)
        })
        .collect()
}
fn plain_args(values: Vec<WireValue>) -> Vec<Value> {
    values
        .into_iter()
        .map(|v| match v {
            WireValue::Plain(v) => v,
            _ => unreachable!("checked plain arguments"),
        })
        .collect()
}
fn has_reference(values: &[WireValue]) -> bool {
    values
        .iter()
        .any(|v| matches!(v, WireValue::Reference { .. } | WireValue::Aggregate(_)))
}
fn result(w: &mut Writer, v: &Option<Value>) -> Result<()> {
    w.byte(v.is_some() as u8);
    if let Some(v) = v {
        value(w, v)?;
    }
    Ok(())
}
fn reference_result(w: &mut Writer, v: &WireValue) -> Result<()> {
    if !matches!(v, WireValue::Reference { .. } | WireValue::Aggregate(_)) {
        return Err("NBP reference result required".into());
    }
    w.byte(1);
    wire_value(w, v)
}
fn read_result(r: &mut Reader<'_>) -> Result<Option<WireValue>> {
    if r.boolean()? {
        Ok(Some(read_wire_value(r)?))
    } else {
        Ok(None)
    }
}
fn contracts(w: &mut Writer, cs: &[Contract]) -> Result<()> {
    w.index(cs.len());
    for c in cs {
        w.id(c.id);
        text(w, &c.name)?;
        w.byte(c.asynchronous as u8);
        w.sig(&c.signature)?;
        if w.0.len() > MAX_PAYLOAD {
            return Err("NBP payload limit".into());
        }
    }
    Ok(())
}
fn read_contracts(r: &mut Reader<'_>, limit: usize) -> Result<Vec<Contract>> {
    let n = r.index()?;
    if n > limit || n > r.bytes.len().saturating_sub(r.pos) {
        return Err("NBP contract count exceeds payload".into());
    }
    let mut contracts = Vec::new();
    for _ in 0..n {
        contracts.push(Contract {
            id: r.raw_id()?,
            name: read_text(r)?,
            asynchronous: r.boolean()?,
            signature: r.sig()?,
        });
    }
    Ok(contracts)
}

impl Frame {
    fn validate_id(&self) -> Result<()> {
        let valid = match &self.message {
            Message::Hello | Message::Config(_) | Message::Close | Message::Release(_) => {
                self.id == 0
            }
            Message::Call { .. }
            | Message::Return(_)
            | Message::CallWithReferences { .. }
            | Message::ReturnReference(_) => self.id % 2 == 1,
            Message::Callback { parent, .. } | Message::CallbackWithReferences { parent, .. } => {
                self.id != 0 && self.id % 2 == 0 && parent % 2 == 1
            }
            Message::CallbackReturn(_) | Message::CallbackReturnReference(_) => {
                self.id != 0 && self.id % 2 == 0
            }
            Message::Error(_) | Message::Cancel => self.id != 0,
        };
        if valid {
            Ok(())
        } else {
            Err("invalid NBP message identity".into())
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate_id()?;
        let mut w = Writer::descriptor(vec![]);
        let tag = match &self.message {
            Message::Hello => {
                w.0.extend_from_slice(b"NBP");
                w.u16(VERSION);
                1
            }
            Message::Config(config) => {
                config.validate()?;
                contracts(&mut w, &config.functions)?;
                contracts(&mut w, &config.callbacks)?;
                2
            }
            Message::Call {
                function,
                args: values,
            } => {
                w.id(*function);
                args(&mut w, values)?;
                3
            }
            Message::Return(v) => {
                result(&mut w, v)?;
                4
            }
            Message::Callback {
                parent,
                function,
                args: values,
            } => {
                w.index(*parent);
                w.id(*function);
                args(&mut w, values)?;
                5
            }
            Message::CallbackReturn(v) => {
                result(&mut w, v)?;
                6
            }
            Message::Error(s) => {
                text(&mut w, s)?;
                7
            }
            Message::Cancel => 8,
            Message::Release(handle) => {
                if *handle == 0 {
                    return Err("invalid NBP handle".into());
                }
                w.index(*handle);
                9
            }
            Message::Close => 10,
            Message::CallWithReferences {
                function,
                args: values,
            } => {
                w.id(*function);
                wire_args(&mut w, values)?;
                3
            }
            Message::ReturnReference(v) => {
                reference_result(&mut w, v)?;
                4
            }
            Message::CallbackWithReferences {
                parent,
                function,
                args: values,
            } => {
                w.index(*parent);
                w.id(*function);
                wire_args(&mut w, values)?;
                5
            }
            Message::CallbackReturnReference(v) => {
                reference_result(&mut w, v)?;
                6
            }
        };
        if w.0.len() > MAX_PAYLOAD {
            return Err("NBP payload limit".into());
        }
        let mut out = vec![tag];
        uint::write_index(&mut out, w.0.len());
        uint::write_index(&mut out, self.id);
        out.extend_from_slice(&w.0);
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::descriptor(bytes);
        let tag = r.byte()?;
        let len = r.index()?;
        if len > MAX_PAYLOAD {
            return Err("NBP payload limit".into());
        }
        let id = r.index()?;
        let payload = r.take(len)?;
        if r.pos != bytes.len() {
            return Err("trailing NBP frame bytes".into());
        }
        Self::decode_payload(tag, id, payload)
    }

    fn decode_payload(tag: u8, id: usize, payload: &[u8]) -> Result<Self> {
        let mut r = Reader::descriptor(payload);
        r.expanded = MAX_PAYLOAD;
        let message = match tag {
            1 => {
                if r.take(3)? != b"NBP" || r.u16()? != VERSION {
                    return Err("incompatible NBP version".into());
                }
                Message::Hello
            }
            2 => {
                let functions = read_contracts(&mut r, MAX_CONTRACTS)?;
                let callbacks = read_contracts(&mut r, MAX_CONTRACTS - functions.len())?;
                let config = Configuration {
                    functions,
                    callbacks,
                };
                config.validate()?;
                Message::Config(config)
            }
            3 => {
                let function = r.raw_id()?;
                let args = read_args(&mut r)?;
                if has_reference(&args) {
                    Message::CallWithReferences { function, args }
                } else {
                    Message::Call {
                        function,
                        args: plain_args(args),
                    }
                }
            }
            4 => match read_result(&mut r)? {
                Some(WireValue::Plain(v)) => Message::Return(Some(v)),
                Some(v) => Message::ReturnReference(v),
                None => Message::Return(None),
            },
            5 => {
                let parent = r.index()?;
                let function = r.raw_id()?;
                let args = read_args(&mut r)?;
                if has_reference(&args) {
                    Message::CallbackWithReferences {
                        parent,
                        function,
                        args,
                    }
                } else {
                    Message::Callback {
                        parent,
                        function,
                        args: plain_args(args),
                    }
                }
            }
            6 => match read_result(&mut r)? {
                Some(WireValue::Plain(v)) => Message::CallbackReturn(Some(v)),
                Some(v) => Message::CallbackReturnReference(v),
                None => Message::CallbackReturn(None),
            },
            7 => Message::Error(read_text(&mut r)?),
            8 => Message::Cancel,
            9 => {
                let handle = r.index()?;
                if handle == 0 {
                    return Err("invalid NBP handle".into());
                }
                Message::Release(handle)
            }
            10 => Message::Close,
            _ => return Err("unknown NBP message type".into()),
        };
        if r.pos != payload.len() {
            return Err("trailing NBP message bytes".into());
        }
        let frame = Self { id, message };
        frame.validate_id()?;
        Ok(frame)
    }

    /// Reads exactly one frame. Any I/O or framing failure requires closing the stream.
    pub fn read_from(stream: &mut impl Read) -> Result<Self> {
        fn read_index(stream: &mut impl Read) -> Result<usize> {
            let mut bytes = [0u8; 65];
            stream
                .read_exact(&mut bytes[..1])
                .map_err(|e| e.to_string())?;
            let width = match bytes[0] {
                0x0b => 1,
                0x22 => 2,
                0x23 => 4,
                0x24 => 8,
                0x25 => 16,
                0x26 => 32,
                0x27 => 64,
                _ => return Err("invalid NBP UINT tag".into()),
            };
            stream
                .read_exact(&mut bytes[1..=width])
                .map_err(|e| e.to_string())?;
            Reader::descriptor(&bytes[..=width]).index()
        }
        let mut tag = [0u8];
        stream.read_exact(&mut tag).map_err(|e| e.to_string())?;
        let len = read_index(stream)?;
        if len > MAX_PAYLOAD {
            return Err("NBP payload limit".into());
        }
        let id = read_index(stream)?;
        let mut payload = vec![0; len];
        stream.read_exact(&mut payload).map_err(|e| e.to_string())?;
        Self::decode_payload(tag[0], id, &payload)
    }

    pub fn write_to(&self, stream: &mut impl Write) -> Result<()> {
        stream
            .write_all(&self.encode()?)
            .map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())
    }
}
