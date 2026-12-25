//! NXBF module codecs and shared typed wire encodings.
#[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
pub(crate) mod bridge;
mod code_section;
pub mod dynamic_section;
mod execution_section;
mod file_section;
mod foreign_section;
mod library_section;
mod linking_section;
pub mod nxbf;
mod resource_section;
mod state_section;
mod tables;
mod ui_section;
mod uint;
use crate::execution::{
    ContextDescriptor, ContextMember, ContextSlot, DescriptorContract, ExecutionDescriptors,
    LoopKind, LoopRegion, MemberContract, ModuleEvent, StructEvent, StructEventSpecialization,
    StructEvents, VStackDescriptor, Visibility,
};
use crate::*;
use std::sync::Arc;
#[cfg(test)]
use tables::MAX_TABLE_EXPANSION;
use tables::{ReadTables, WriteTables, TYPE_TABLE_REF};
/// Stable NXBC wire tag, independent of Rust enum layout or operands.
pub fn opcode_tag(op: &Op) -> u8 {
    match op {
        Op::Const(..) => 0,
        Op::LoadLocal(..) => 1,
        Op::StoreLocal(..) => 2,
        Op::LoadState(..) => 3,
        Op::StoreState(..) => 4,
        Op::Add(..) => 5,
        Op::Sub(..) => 6,
        Op::Mul(..) => 7,
        Op::Div(..) => 8,
        Op::Rem(..) => 9,
        Op::Neg(..) => 10,
        Op::Eq(..) => 11,
        Op::Lt(..) => 12,
        Op::Le(..) => 13,
        Op::Not => 14,
        Op::And => 15,
        Op::Or => 16,
        Op::Call(..) => 17,
        Op::CallImport(..) => 18,
        Op::Jump(..) => 19,
        Op::JumpFalse(..) | Op::JumpFalseBlock(..) => 20,
        Op::Pop => 21,
        Op::Return => 22,
        Op::CallHost(..) => 23,
        Op::ToText => 24,
        Op::Concat => 25,
        Op::Make(..) => 26,
        Op::Field(..) => 27,
        Op::SetField(..) => 28,
        Op::Index => 29,
        Op::Len => 30,
        Op::Append => 31,
        Op::SetIndex => 32,
        Op::RemoveKey => 33,
        Op::IsSome => 34,
        Op::UnwrapOr => 35,
        Op::Unwrap => 36,
        Op::Slice => 37,
        Op::AwaitCall(..) => 38,
        Op::AwaitHost(..) => 39,
        Op::AwaitImport(..) => 40,
        Op::DeferCall(..) => 41,
        Op::DeferImport(..) => 42,
        Op::ErrorNew => 43,
        Op::ErrorMessage => 44,
        Op::Convert(..) => 46,
        Op::RangeKey => 47,
        Op::RangeValue => 48,
        Op::LoopEnter => 49,
        Op::LoopBack(..) => 50,
        Op::Emit(..) => 51,
        Op::ScheduleTimer(..) => 53,
        Op::CancelTimer(..) => 54,
        Op::CancelTask(..) => 55,
        Op::ContextCreate(..) => 56,
        Op::ContextLoad(..) => 57,
        Op::ContextStore(..) => 58,
        Op::RefEqual => 59,
        Op::FunctionRef(..) => 60,
        Op::FunctionRefImport(..) => 61,
        Op::ContextFunctionRef(..) => 62,
        Op::CallIndirect => 63,
        Op::AwaitIndirect => 64,
        Op::CallContext(..) => 65,
        Op::AwaitContext(..) => 66,
        Op::VStackCreate(..) => 67,
        Op::VStackSetBudget => 68,
        Op::VStackStart => 69,
        Op::VStackStatus => 70,
        Op::VStackCancel => 71,
        Op::VStackYield => 72,
        Op::VStackSuspend => 73,
        Op::VStackResume => 74,
        Op::VStackJoin => 75,
        Op::VStackFunctionRef(..) => 76,
        Op::SubscribeHost(..) => 77,
        Op::UnsubscribeHost => 78,
        Op::CallNSI(..) => 79,
        Op::AwaitNSI(..) => 80,
        Op::SubscribeNSI(..) => 81,
        Op::UnsubscribeNSI => 82,
        Op::Feature(..) => 83,
        Op::RestrictOpcode(..) => 84,
        Op::Info(..) => info::OPCODE,
        Op::HasChunk => 86,
        Op::ReadChunk => 87,
        Op::JitMark => 88,
        Op::JitEnd => 89,
        Op::TakeLocal(..) => 90,
        Op::TakeIndex => 91,
    }
}

/// Validates a regular opcode tag; reserved holes are not instructions.
pub fn is_opcode_tag(tag: u8) -> bool {
    matches!(tag, 0..=44 | 46..=51 | 53..=91)
}

/// NXBC encoder accumulating bytes within the available address space.
///
/// A module has shared tables and variable counts. Without tables there are two forms:
/// host messages use the same variable counts. Type descriptors, whose bytes also name
/// types, keep 16-bit counts and have an escape for larger ones.
struct Writer(Vec<u8>, Option<WriteTables>, bool);

/// A 16-bit count with this value is followed by the actual count in 64 bits.
const WIDE_COUNT: u16 = u16::MAX;

impl Writer {
    /// A host message.
    fn message(bytes: Vec<u8>) -> Self {
        Self(bytes, None, true)
    }

    /// Type descriptors and formats that existed before variable counts.
    fn descriptor(bytes: Vec<u8>) -> Self {
        Self(bytes, None, false)
    }

    /// Payloads of a module.
    fn module(bytes: Vec<u8>) -> Self {
        Self(bytes, Some(WriteTables::new_nxbf()), true)
    }

    /// Appends `n` (`u8`) to the writer buffer and returns `()`.
    fn byte(&mut self, n: u8) {
        self.0.push(n);
    }

    /// Appends `n` (`u16`) in little-endian order and returns `()`.
    fn u16(&mut self, n: u16) {
        self.0.extend(n.to_le_bytes());
    }

    /// Writes a file-local symbol index in a module, or the unchanged
    /// 16-byte identifier in a standalone wire payload.
    fn id(&mut self, id: Id) {
        if let Some(tables) = self.1.as_mut() {
            let index = tables.symbol(id);
            self.index(index);
        } else {
            self.0.extend(id.bytes());
        }
    }

    fn index(&mut self, index: usize) {
        uint::write_index(&mut self.0, index);
    }

    /// Writes a structural count using the selected container encoding.
    ///
    /// Every count can be encoded.
    fn count(&mut self, n: usize) -> Result<()> {
        self.size(n as u64);
        Ok(())
    }

    fn size(&mut self, n: u64) {
        if self.2 {
            uint::write(&mut self.0, n);
        } else if let Some(n) = u16::try_from(n).ok().filter(|n| *n != WIDE_COUNT) {
            self.u16(n);
        } else {
            self.u16(WIDE_COUNT);
            self.0.extend(n.to_le_bytes());
        }
    }

    /// Writes the length-prefixed UTF-8 bytes of identifier `s` (`&str`).
    /// Returns `Ok(())` after extending the writer buffer.
    ///
    /// # Errors
    ///
    /// Rejects invalid names or counts that exceed the wire representation.
    fn name(&mut self, s: &str) -> Result<()> {
        if !valid_name(s) {
            return Err("invalid name".into());
        }
        self.count(s.len())?;
        self.0.extend(s.as_bytes());
        Ok(())
    }

    /// Writes the existing type wire format using an explicit work stack.
    fn ty(&mut self, ty: &Type) {
        if self.1.is_none() {
            self.ty_qualified(ty, None);
            return;
        }
        // Preserve the existing one-byte scalar and opaque-reference tags.
        let mut raw = Writer::descriptor(Vec::new());
        raw.ty_qualified(ty, None);
        if raw.0.len() == 1 {
            self.byte(raw.0[0]);
        } else {
            let tables = self.1.as_mut().unwrap();
            tables.charge(raw.0.len());
            let (index, _) = tables.types.intern(raw.0);
            self.byte(TYPE_TABLE_REF);
            self.index(index);
        }
    }

    fn ty_qualified(&mut self, ty: &Type, module: Option<&str>) {
        enum Step<'a> {
            Type(&'a Type),
            FieldName(&'a str),
            Void,
        }
        let mut pending = vec![Step::Type(ty)];
        while let Some(step) = pending.pop() {
            match step {
                Step::FieldName(name) => self.raw_name(name),
                Step::Void => self.byte(0),
                Step::Type(t) => match t {
                    Type::Int => self.byte(1),
                    Type::Byte => self.byte(11),
                    Type::Float64 => self.byte(12),
                    Type::Float(w) => self.byte(w.tag()),
                    Type::Bool => self.byte(2),
                    Type::String => self.byte(3),
                    Type::Error => self.byte(9),
                    Type::Enum(name, base, members) => {
                        self.byte(19);
                        self.raw_name(name);
                        self.byte(if *base == EnumBase::Byte { 11 } else { 1 });
                        self.size(members.len() as u64);
                        for (member, number) in members.iter() {
                            self.raw_name(member);
                            if *base == EnumBase::Byte {
                                self.byte(*number as u8);
                            } else {
                                self.0.extend(number.to_le_bytes());
                            }
                        }
                    }
                    Type::Reference(reference) => match reference {
                        ReferenceType::Context(id) | ReferenceType::VStack(id) => {
                            self.byte(if matches!(reference, ReferenceType::Context(_)) {
                                13
                            } else {
                                14
                            });
                            let path = id.module.as_deref().or(module);
                            self.byte(path.is_some() as u8);
                            if let Some(path) = path {
                                self.raw_name(path);
                            }
                            self.raw_name(&id.name);
                            write_symbol_version(self, id.version);
                        }
                        ReferenceType::HostSubscription => self.byte(16),
                        ReferenceType::NsiSubscription => self.byte(17),
                        ReferenceType::TcpConnection => self.byte(26),
                        ReferenceType::UdpSocket => self.byte(27),
                        ReferenceType::TlsConnection => self.byte(28),
                        ReferenceType::WebSocketConnection => self.byte(29),
                        ReferenceType::SshConnection => self.byte(30),
                        ReferenceType::SshChannel => self.byte(31),
                        ReferenceType::WebRtcPeerConnection => self.byte(32),
                        ReferenceType::WebRtcDataChannel => self.byte(33),
                        ReferenceType::Process => self.byte(34),
                        ReferenceType::StructInstance(owner) => {
                            self.byte(18);
                            pending.push(Step::Type(owner));
                        }
                        ReferenceType::Callable {
                            asynchronous,
                            signature,
                        } => {
                            self.byte(15);
                            self.byte(*asynchronous as u8);
                            self.size(signature.args.len() as u64);
                            pending.push(signature.result.as_ref().map_or(Step::Void, Step::Type));
                            pending.extend(signature.args.iter().rev().map(Step::Type));
                        }
                    },
                    Type::Tuple(types) => {
                        self.byte(10);
                        self.size(types.len() as u64);
                        pending.extend(types.iter().rev().map(Step::Type));
                    }
                    Type::Array(len, element) => {
                        self.byte(4);
                        self.size(*len);
                        pending.push(Step::Type(element));
                    }
                    Type::Slice(element) => {
                        self.byte(5);
                        pending.push(Step::Type(element));
                    }
                    Type::Map(key, value) => {
                        self.byte(6);
                        pending.push(Step::Type(value));
                        pending.push(Step::Type(key));
                    }
                    Type::Optional(element) => {
                        self.byte(7);
                        pending.push(Step::Type(element));
                    }
                    Type::Struct(name, fields) => {
                        self.byte(8);
                        self.raw_name(name);
                        self.size(fields.len() as u64);
                        for (name, ty) in fields.iter().rev() {
                            pending.push(Step::Type(ty));
                            pending.push(Step::FieldName(name));
                        }
                    }
                },
            }
        }
    }

    /// Writes the length-prefixed import path `s` (`&str`). Returns `Ok(())`.
    ///
    /// # Errors
    ///
    /// Rejects invalid import paths and count overflow.
    fn path(&mut self, s: &str) -> Result<()> {
        if !valid_import_path(s) {
            return Err("invalid import path".into());
        }
        self.count(s.len())?;
        self.0.extend(s.as_bytes());
        Ok(())
    }

    /// Appends the byte length and the UTF-8 bytes of `s` (`&str`) without validating
    /// the name.
    fn raw_name(&mut self, s: &str) {
        self.size(s.len() as u64);
        self.0.extend(s.as_bytes());
    }

    /// Writes a count followed by each type in `ts` (`&[Type]`).
    /// Returns `Ok(())` after appending the encoded list.
    ///
    /// # Errors
    ///
    /// Every list can be encoded.
    fn types(&mut self, ts: &[Type]) -> Result<()> {
        self.count(ts.len())?;
        for t in ts {
            self.ty(t);
        }
        Ok(())
    }

    /// Appends the argument list and optional return type of `s` (`&Signature`).
    /// A zero result tag denotes no return value. Returns `Ok(())`.
    ///
    /// # Errors
    ///
    /// Every signature can be encoded.
    fn sig(&mut self, s: &Signature) -> Result<()> {
        if self.1.is_none() {
            return self.sig_inline(s);
        }
        let start = self.0.len();
        let before = self.1.as_ref().unwrap().expanded;
        self.sig_inline(s)?;
        let bytes = self.0.split_off(start);
        let tables = self.1.as_mut().unwrap();
        let cost = tables
            .expanded
            .saturating_sub(before)
            .saturating_add(bytes.len());
        tables.charge(bytes.len());
        let (index, inserted) = tables.signatures.intern(bytes);
        // The decoder validates each table entry once in addition to its uses.
        if inserted {
            tables.charge(cost);
        }
        self.index(index);
        Ok(())
    }

    fn sig_inline(&mut self, s: &Signature) -> Result<()> {
        self.types(&s.args)?;
        match &s.result {
            Some(t) => self.ty(t),
            None => self.byte(0),
        }
        Ok(())
    }

    /// Appends the type and value body of a previously validated value.
    fn val(&mut self, v: &Value) -> Result<()> {
        self.ty(&v.ty());
        self.value_body(v)
    }

    /// Writes nested value payloads iteratively, retaining the existing byte layout.
    fn value_body(&mut self, value: &Value) -> Result<()> {
        self.value_body_with(value, |w, v| {
            match v {
                Value::NullReference(_) => w.byte(0),
                _ => unreachable!("live references must be rejected before encoding"),
            }
            Ok(())
        })
    }

    // NBP supplies its own reference-leaf encoding; ordinary literals stay unchanged.
    fn value_body_with(
        &mut self,
        value: &Value,
        mut reference: impl FnMut(&mut Self, &Value) -> Result<()>,
    ) -> Result<()> {
        let mut pending = vec![value.clone()];
        while let Some(v) = pending.pop() {
            let v = &v;
            if let Some((id, len)) = self
                .1
                .as_ref()
                .and_then(|tables| resource_section::literal_reference(tables, v))
            {
                self.1.as_mut().unwrap().charge(len);
                self.byte(resource_section::FILE_VALUE);
                self.index(id);
                continue;
            }
            match v {
                Value::NullReference(_) | Value::LiveReference(_) => reference(self, v)?,
                Value::Int(i) => self.0.extend(i.to_le_bytes()),
                Value::Byte(i) => self.byte(*i),
                Value::Enum(ty, number) => match ty {
                    Type::Enum(_, EnumBase::Byte, _) => self.byte(*number as u8),
                    Type::Enum(_, EnumBase::Int, _) => self.0.extend(number.to_le_bytes()),
                    _ => unreachable!("invalid enum value"),
                },
                Value::Float64(i) => self.0.extend(i.to_le_bytes()),
                Value::Float(_, bytes) => self.0.extend(bytes.as_ref()),
                Value::Bool(b) => self.byte(*b as u8),
                Value::String(s) => {
                    self.count(s.len())?;
                    self.0.extend(s.as_bytes());
                }
                Value::Error(e) => {
                    self.byte(e.is_some() as u8);
                    if let Some(s) = e {
                        self.count(s.len())?;
                        self.0.extend(s.as_bytes());
                    }
                }
                Value::Tuple(_, items) => {
                    self.count(items.len())?;
                    pending.extend(items.iter().rev().cloned());
                }
                Value::Sequence(_, items) => {
                    self.count(items.len())?;
                    pending.extend(items.iter().rev().cloned());
                }
                Value::Record(_, storage) => {
                    if let Some(tables) = self.1.as_mut() {
                        tables.charge(storage.allocated_bytes());
                    }
                    let items = storage.fields()?;
                    self.count(items.len())?;
                    pending.extend(items.into_iter().rev());
                }
                Value::Map(_, items) => {
                    self.count(items.len())?;
                    for (key, value) in items.iter().rev() {
                        pending.push(value.clone());
                        pending.push(key.clone());
                    }
                }
                Value::Optional(_, value) => {
                    self.byte(value.is_some() as u8);
                    if let Some(value) = value {
                        pending.push(value.as_ref().clone());
                    }
                }
            }
        }
        Ok(())
    }

    /// Serializes instruction `o` (`Op`) to its opcode and required operands.
    /// Appends bytes to the writer, rejecting unrepresentable operand lengths.
    fn op(&mut self, o: Op) -> Result<()> {
        use Op::*;
        let (tag, operand) = match o {
            Const(v) => {
                self.byte(0);
                self.val(&v)?;
                return Ok(());
            }
            LoadLocal(i) => (1, Some(i)),
            StoreLocal(i) => (2, Some(i)),
            LoadState(i) => (3, Some(i)),
            StoreState(i) => (4, Some(i)),
            Add(t) => {
                self.byte(5);
                self.ty(&t);
                return Ok(());
            }
            Sub(t) => {
                self.byte(6);
                self.ty(&t);
                return Ok(());
            }
            Mul(t) => {
                self.byte(7);
                self.ty(&t);
                return Ok(());
            }
            Div(t) => {
                self.byte(8);
                self.ty(&t);
                return Ok(());
            }
            Rem(t) => {
                self.byte(9);
                self.ty(&t);
                return Ok(());
            }
            Neg(t) => {
                self.byte(10);
                self.ty(&t);
                return Ok(());
            }
            Eq(t) => {
                self.byte(11);
                self.ty(&t);
                return Ok(());
            }
            Lt(t) => {
                self.byte(12);
                self.ty(&t);
                return Ok(());
            }
            Le(t) => {
                self.byte(13);
                self.ty(&t);
                return Ok(());
            }
            Not => (14, None),
            And => (15, None),
            Or => (16, None),
            Emit(i) => {
                self.byte(51);
                self.id(i);
                return Ok(());
            }
            Call(i) => {
                self.byte(17);
                self.id(i);
                return Ok(());
            }
            CallImport(i) => {
                self.byte(18);
                self.id(i);
                return Ok(());
            }
            CallHost(i) => {
                self.byte(23);
                self.id(i);
                return Ok(());
            }
            Jump(i) => (19, Some(i)),
            JumpFalse(i) => {
                // The marker below is no target, so the targets from there on move up by one.
                let skipped = u64::from(i >= BLOCK_MARKER);
                (20, Some(i.checked_add(skipped).ok_or("jump range")?))
            }
            JumpFalseBlock(other, end) => {
                self.byte(20);
                self.size(BLOCK_MARKER);
                self.size(other);
                self.size(end);
                return Ok(());
            }
            Pop => (21, None),
            Return => (22, None),
            ToText => (24, None),
            Concat => (25, None),
            Convert(t) => {
                self.byte(46);
                self.ty(&t);
                return Ok(());
            }
            RangeKey => (47, None),
            RangeValue => (48, None),
            LoopEnter => (49, None),
            LoopBack(i) => (50, Some(i)),
            Make(t, n) => {
                self.byte(26);
                self.ty(&t);
                self.count(n as usize)?;
                return Ok(());
            }
            Field(i) => (27, Some(i)),
            SetField(i) => (28, Some(i)),
            Index => (29, None),
            Len => (30, None),
            Append => (31, None),
            SetIndex => (32, None),
            RemoveKey => (33, None),
            IsSome => (34, None),
            UnwrapOr => (35, None),
            Unwrap => (36, None),
            Slice => (37, None),
            AwaitCall(i) => {
                self.byte(38);
                self.id(i);
                return Ok(());
            }
            AwaitHost(i) => {
                self.byte(39);
                self.id(i);
                return Ok(());
            }
            AwaitImport(i) => {
                self.byte(40);
                self.id(i);
                return Ok(());
            }
            DeferCall(i) => {
                self.byte(41);
                self.id(i);
                return Ok(());
            }
            DeferImport(i) => {
                self.byte(42);
                self.id(i);
                return Ok(());
            }
            ErrorNew => (43, None),
            ErrorMessage => (44, None),
            HasChunk => (86, None),
            ReadChunk => (87, None),
            JitMark => (88, None),
            JitEnd => (89, None),
            TakeLocal(i) => (90, Some(i)),
            TakeIndex => (91, None),
            ScheduleTimer(i) => {
                self.byte(53);
                self.id(i);
                return Ok(());
            }
            CancelTimer(i) => {
                self.byte(54);
                self.id(i);
                return Ok(());
            }
            CancelTask(i) => {
                self.byte(55);
                self.id(i);
                return Ok(());
            }
            ContextCreate(i) => {
                self.byte(56);
                self.id(i);
                return Ok(());
            }
            ContextLoad(i) => (57, Some(i)),
            ContextStore(i) => (58, Some(i)),
            RefEqual => (59, None),
            FunctionRef(i) => {
                self.byte(60);
                self.id(i);
                return Ok(());
            }
            FunctionRefImport(i) => {
                self.byte(61);
                self.id(i);
                return Ok(());
            }
            ContextFunctionRef(i) => {
                self.byte(62);
                self.id(i);
                return Ok(());
            }
            CallIndirect => (63, None),
            AwaitIndirect => (64, None),
            CallContext(i) => {
                self.byte(65);
                self.id(i);
                return Ok(());
            }
            AwaitContext(i) => {
                self.byte(66);
                self.id(i);
                return Ok(());
            }
            VStackCreate(i) => {
                self.byte(67);
                self.id(i);
                return Ok(());
            }
            VStackSetBudget => (68, None),
            VStackStart => (69, None),
            VStackStatus => (70, None),
            VStackCancel => (71, None),
            VStackYield => (72, None),
            VStackSuspend => (73, None),
            VStackResume => (74, None),
            VStackJoin => (75, None),
            VStackFunctionRef(i) => {
                self.byte(76);
                self.id(i);
                return Ok(());
            }
            SubscribeHost(event, handler) => {
                self.byte(77);
                self.id(event.id);
                self.path(&event.alias)?;
                self.name(&event.name)?;
                self.types(&event.args)?;
                self.id(handler);
                return Ok(());
            }
            UnsubscribeHost => (78, None),
            CallNSI(contract) => {
                self.byte(79);
                return self.nsi_function(&contract);
            }
            AwaitNSI(contract) => {
                self.byte(80);
                return self.nsi_function(&contract);
            }
            SubscribeNSI(event, handler) => {
                self.byte(81);
                self.nsi_symbol(&event.symbol)?;
                self.types(&event.args)?;
                self.id(handler);
                return Ok(());
            }
            UnsubscribeNSI => (82, None),
            Feature(id, operands) => {
                self.byte(83);
                self.u16(id);
                self.count(operands.len())?;
                self.0.extend_from_slice(&operands);
                return Ok(());
            }
            Info(query) => {
                self.byte(info::OPCODE);
                self.byte(query as u8);
                return Ok(());
            }
            RestrictOpcode(target, mode) => {
                self.byte(84);
                match target {
                    RestrictionTarget::Opcode(tag) => {
                        self.byte(0);
                        self.byte(tag);
                    }
                    RestrictionTarget::Feature(id) => {
                        self.byte(1);
                        self.u16(id);
                    }
                }
                self.byte(match mode {
                    RestrictionMode::Skip => 0,
                    RestrictionMode::Trap => 1,
                });
                return Ok(());
            }
        };
        self.byte(tag);
        if let Some(i) = operand {
            self.size(i);
        }
        Ok(())
    }

    fn nsi_symbol(&mut self, symbol: &NsiSymbol) -> Result<()> {
        self.id(symbol.manufacturer);
        self.id(symbol.namespace);
        self.name(&symbol.name)?;
        write_symbol_version(self, symbol.version);
        Ok(())
    }

    fn nsi_function(&mut self, contract: &NsiFunction) -> Result<()> {
        self.nsi_symbol(&contract.symbol)?;
        self.byte(contract.asynchronous as u8);
        self.sig(&contract.signature)
    }
}
/// Encodes an exact NSI contract as operands of the NSI availability feature.
pub fn encode_nsi_contract(contract: &NsiFunction) -> Result<Vec<u8>> {
    let mut writer = Writer::descriptor(vec![]);
    writer.nsi_function(contract)?;
    Ok(writer.0)
}

/// Decodes the exact contract; no extra operand bytes are accepted.
pub fn decode_nsi_contract(bytes: &[u8]) -> Result<NsiFunction> {
    let mut reader = Reader::descriptor(bytes);
    let contract = NsiFunction {
        symbol: reader.nsi_symbol()?,
        asynchronous: reader.boolean()?,
        signature: reader.sig()?,
    };
    if reader.pos != bytes.len() {
        return Err("trailing NSI contract bytes".into());
    }
    Ok(contract)
}

/// Logical wire size of a validated symbolic NSI contract for runtime accounting.
#[cfg(feature = "runtime")]
pub(crate) fn nsi_contract_size(contract: &NsiFunction) -> Result<usize> {
    let mut writer = Writer::descriptor(vec![]);
    writer.nsi_function(contract)?;
    Ok(writer.0.len())
}

#[cfg(feature = "runtime")]
pub(crate) fn nsi_result_size(result: Option<&Type>) -> usize {
    let mut writer = Writer::descriptor(vec![]);
    if let Some(ty) = result {
        writer.ty(ty);
    }
    writer.0.len()
}

/// In the place of the target of a conditional jump: the two targets of a
/// `JumpFalseBlock` follow, which shares the opcode.
const BLOCK_MARKER: u64 = 65_535;

/// Cursor over a borrowed NXBC buffer; structural work is bounded by the input length.
struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    nodes: usize,
    tables: Option<Arc<ReadTables<'a>>>,
    expanded: usize,
    variable_counts: bool,
}
impl<'a> Reader<'a> {
    /// A host message or module payload, see [`Writer`].
    fn raw(bytes: &'a [u8]) -> Self {
        Self {
            variable_counts: true,
            ..Self::descriptor(bytes)
        }
    }

    fn descriptor(bytes: &'a [u8]) -> Self {
        Self {
            variable_counts: false,
            bytes,
            pos: 0,
            nodes: bytes.len(),
            tables: None,
            expanded: usize::MAX,
        }
    }

    fn charge_expansion(&mut self, bytes: usize) -> Result<()> {
        self.expanded = self
            .expanded
            .checked_sub(bytes)
            .ok_or("binary table expansion budget exceeded")?;
        crate::limits::charge_load(bytes)
    }

    fn index(&mut self) -> Result<usize> {
        uint::read_index(self)
    }

    /// Charges one decoded structural node before allocating its representation.
    /// Returns an error when the decoded node count exceeds the input byte count.
    fn charge_node(&mut self) -> Result<()> {
        self.nodes = self
            .nodes
            .checked_sub(1)
            .ok_or("binary structural work budget exceeded")?;
        crate::limits::charge_load(std::mem::size_of::<Value>())
    }

    /// Reads the next `n` (`usize`) bytes as a borrowed slice (`&'a [u8]`)
    /// and advances the cursor only on success.
    ///
    /// # Errors
    ///
    /// Rejects offset arithmetic overflow and truncated input.
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or("offset overflow")?;
        let b = self.bytes.get(self.pos..end).ok_or("truncated binary")?;
        self.pos = end;
        Ok(b)
    }

    /// Consumes and returns one `u8` from the reader.
    ///
    /// # Errors
    ///
    /// Returns an error if input is exhausted.
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    /// Consumes two little-endian bytes and returns a `u16`.
    ///
    /// # Errors
    ///
    /// Returns an error on truncated input or failed byte-array conversion.
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(
            self.take(2)?.try_into().map_err(|_| "u16")?,
        ))
    }

    /// Resolves a file-local symbol index, or reads an unchanged raw identifier.
    /// Rejects invalid indices, truncated input and zero raw IDs.
    fn id(&mut self) -> Result<Id> {
        if let Some(tables) = self.tables.clone() {
            let index = self.index()?;
            return tables
                .symbols
                .get(index)
                .copied()
                .ok_or_else(|| "invalid symbol table index".into());
        }
        self.raw_id()
    }

    fn raw_id(&mut self) -> Result<Id> {
        Id::new(u128::from_le_bytes(
            self.take(16)?.try_into().map_err(|_| "id")?,
        ))
    }

    /// Reads a structural count and checks it against the supplied semantic bound.
    ///
    /// # Errors
    ///
    /// Rejects truncated input and counts exceeding the supplied bound.
    /// The count bytes are consumed before the limit check.
    fn count(&mut self, max: usize) -> Result<usize> {
        let n = usize::try_from(self.size()?).map_err(|_| "count exceeds platform capacity")?;
        if n > max {
            Err("count limit".into())
        } else {
            Ok(n)
        }
    }

    fn size(&mut self) -> Result<u64> {
        if self.variable_counts {
            return uint::read(self);
        }
        let short = self.u16()?;
        if short != WIDE_COUNT {
            return Ok(short.into());
        }
        let n = u64::from_le_bytes(self.take(8)?.try_into().map_err(|_| "wide count")?);
        if n < WIDE_COUNT.into() {
            return Err("nonminimal count".into());
        }
        Ok(n)
    }

    /// Reads a length-prefixed UTF-8 identifier and returns an owned `String`.
    ///
    /// # Errors
    ///
    /// Rejects excessive lengths, truncated bytes, invalid UTF-8, and invalid names.
    /// The cursor may advance before validation fails.
    fn name(&mut self) -> Result<String> {
        let n = self.count(FORMAT_COUNT)?;
        let s = std::str::from_utf8(self.take(n)?).map_err(|_| "invalid utf8")?;
        if !valid_name(s) {
            return Err("invalid name".into());
        }
        Ok(s.into())
    }

    /// Reads and validates a length-prefixed import path as an owned `String`.
    ///
    /// # Errors
    ///
    /// Rejects excessive lengths, truncated input, invalid UTF-8, and invalid paths.
    /// The cursor may advance on failure.
    fn path(&mut self) -> Result<String> {
        let n = self.count(FORMAT_COUNT)?;
        let s = std::str::from_utf8(self.take(n)?).map_err(|_| "invalid utf8")?;
        if !valid_import_path(s) {
            return Err("invalid import path".into());
        }
        Ok(s.into())
    }

    /// Consumes a canonical boolean byte and returns `bool` (0 or 1).
    ///
    /// # Errors
    ///
    /// Rejects truncated input and all byte values other than 0 and 1.
    fn boolean(&mut self) -> Result<bool> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("invalid bool".into()),
        }
    }

    /// Reads a complete `Type` using the reader’s structural budget and validates it.
    ///
    /// # Errors
    ///
    /// Rejects malformed, truncated, unsupported, or excessively complex types.
    /// The cursor may advance on failure.
    fn ty(&mut self) -> Result<Type> {
        let tag = self.byte()?;
        let t = self.ty_tag(tag)?;
        t.validate()?;
        Ok(t)
    }

    /// Decodes type tags with heap-backed frames, without a separate depth cap.
    fn ty_tag(&mut self, b: u8) -> Result<Type> {
        if b == TYPE_TABLE_REF {
            self.charge_node()?;
            let index = self.index()?;
            let tables = self.tables.as_ref().ok_or("type table unavailable")?;
            let bytes = *tables.types.get(index).ok_or("invalid type table index")?;
            self.charge_expansion(bytes.len())?;
            return tables::decode_type(bytes);
        }
        // Table entries use the old self-contained type encoding. Module
        // payloads may only carry one-byte types or an explicit table reference.
        if self.tables.is_some() && !tables::inline_type(b) {
            return Err("noncanonical inline NXBC type".into());
        }
        enum Frame {
            Tuple(usize, Vec<Type>),
            Array(u64),
            Slice,
            Optional,
            Map(Option<Type>),
            Struct(String, usize, Vec<(String, Type)>, String),
            CallableArgs(bool, usize, Vec<Type>),
            CallableResult(bool, Vec<Type>),
            StructInstance,
        }
        let mut frames = Vec::<Frame>::new();
        let mut next_tag = Some(b);
        let mut completed: Option<Type> = None;
        loop {
            if let Some(tag) = next_tag.take() {
                self.charge_node()?;
                match tag {
                    1 => completed = Some(Type::Int),
                    11 => completed = Some(Type::Byte),
                    12 => completed = Some(Type::Float64),
                    20..=25 => completed = Some(Type::Float(FloatWidth::from_tag(tag).unwrap())),
                    2 => completed = Some(Type::Bool),
                    3 => completed = Some(Type::String),
                    9 => completed = Some(Type::Error),
                    19 => {
                        let name = self.name()?;
                        let base = match self.byte()? {
                            1 => EnumBase::Int,
                            11 => EnumBase::Byte,
                            _ => return Err("invalid enum base".into()),
                        };
                        let count = self.count(FORMAT_COUNT)?;
                        let mut members = Vec::new();
                        for _ in 0..count {
                            self.charge_node()?;
                            let member = self.name()?;
                            let number = if base == EnumBase::Byte {
                                i64::from(self.byte()?)
                            } else {
                                i64::from_le_bytes(
                                    self.take(8)?.try_into().map_err(|_| "enum int")?,
                                )
                            };
                            members.push((member, number));
                        }
                        let ty = Type::Enum(name, base, members.into());
                        ty.validate()?;
                        completed = Some(ty);
                    }
                    16 => completed = Some(Type::Reference(ReferenceType::HostSubscription)),
                    17 => completed = Some(Type::Reference(ReferenceType::NsiSubscription)),
                    26 => completed = Some(Type::Reference(ReferenceType::TcpConnection)),
                    27 => completed = Some(Type::Reference(ReferenceType::UdpSocket)),
                    28 => completed = Some(Type::Reference(ReferenceType::TlsConnection)),
                    29 => completed = Some(Type::Reference(ReferenceType::WebSocketConnection)),
                    30 => completed = Some(Type::Reference(ReferenceType::SshConnection)),
                    31 => completed = Some(Type::Reference(ReferenceType::SshChannel)),
                    32 => completed = Some(Type::Reference(ReferenceType::WebRtcPeerConnection)),
                    33 => completed = Some(Type::Reference(ReferenceType::WebRtcDataChannel)),
                    34 => completed = Some(Type::Reference(ReferenceType::Process)),
                    18 => {
                        frames.push(Frame::StructInstance);
                        next_tag = Some(self.byte()?);
                    }
                    13 | 14 => {
                        let module = if self.boolean()? {
                            Some(self.path()?)
                        } else {
                            None
                        };
                        let name = self.name()?;
                        let version = read_symbol_version(self)?;
                        let id = DescriptorRef {
                            module,
                            name,
                            version,
                        };
                        completed = Some(Type::Reference(if tag == 13 {
                            ReferenceType::Context(id)
                        } else {
                            ReferenceType::VStack(id)
                        }));
                    }
                    15 => {
                        let asynchronous = self.boolean()?;
                        let count = self.count(FORMAT_COUNT)?;
                        if count == 0 {
                            let tag = self.byte()?;
                            if tag == 0 {
                                completed = Some(Type::Reference(ReferenceType::Callable {
                                    asynchronous,
                                    signature: Arc::new(Signature {
                                        args: vec![],
                                        result: None,
                                    }),
                                }));
                            } else {
                                frames.push(Frame::CallableResult(asynchronous, vec![]));
                                next_tag = Some(tag);
                            }
                        } else {
                            frames.push(Frame::CallableArgs(asynchronous, count, Vec::new()));
                            next_tag = Some(self.byte()?);
                        }
                    }
                    10 => {
                        let count = self.count(FORMAT_COUNT)?;
                        if count == 0 {
                            completed = Some(Type::Tuple(Vec::new().into()));
                        } else {
                            frames.push(Frame::Tuple(count, Vec::new()));
                            next_tag = Some(self.byte()?);
                        }
                    }
                    4 => {
                        let count = self.size()?;
                        frames.push(Frame::Array(count));
                        next_tag = Some(self.byte()?);
                    }
                    5 => {
                        frames.push(Frame::Slice);
                        next_tag = Some(self.byte()?);
                    }
                    7 => {
                        frames.push(Frame::Optional);
                        next_tag = Some(self.byte()?);
                    }
                    6 => {
                        frames.push(Frame::Map(None));
                        next_tag = Some(self.byte()?);
                    }
                    8 => {
                        let name = self.name()?;
                        let count = self.count(FORMAT_COUNT)?;
                        if count == 0 {
                            completed = Some(Type::Struct(name, Vec::new().into()));
                        } else {
                            let first = self.name()?;
                            frames.push(Frame::Struct(name, count, Vec::new(), first));
                            next_tag = Some(self.byte()?);
                        }
                    }
                    _ => return Err("invalid type".into()),
                }
            }
            if let Some(ty) = completed.take() {
                match frames.pop() {
                    None => return Ok(ty),
                    Some(Frame::StructInstance) => {
                        completed =
                            Some(Type::Reference(ReferenceType::StructInstance(Arc::new(ty))));
                    }
                    Some(Frame::CallableArgs(asynchronous, remaining, mut args)) => {
                        args.push(ty);
                        if remaining == 1 {
                            let tag = self.byte()?;
                            if tag == 0 {
                                completed = Some(Type::Reference(ReferenceType::Callable {
                                    asynchronous,
                                    signature: Arc::new(Signature { args, result: None }),
                                }));
                            } else {
                                frames.push(Frame::CallableResult(asynchronous, args));
                                next_tag = Some(tag);
                            }
                        } else {
                            frames.push(Frame::CallableArgs(asynchronous, remaining - 1, args));
                            next_tag = Some(self.byte()?);
                        }
                    }
                    Some(Frame::CallableResult(asynchronous, args)) => {
                        completed = Some(Type::Reference(ReferenceType::Callable {
                            asynchronous,
                            signature: Arc::new(Signature {
                                args,
                                result: Some(ty),
                            }),
                        }));
                    }
                    Some(Frame::Array(n)) => completed = Some(Type::Array(n, Arc::new(ty))),
                    Some(Frame::Slice) => completed = Some(Type::Slice(Arc::new(ty))),
                    Some(Frame::Optional) => completed = Some(Type::Optional(Arc::new(ty))),
                    Some(Frame::Map(None)) => {
                        frames.push(Frame::Map(Some(ty)));
                        next_tag = Some(self.byte()?);
                    }
                    Some(Frame::Map(Some(key))) => {
                        completed = Some(Type::Map(Arc::new(key), Arc::new(ty)))
                    }
                    Some(Frame::Tuple(mut remaining, mut types)) => {
                        types.push(ty);
                        remaining -= 1;
                        if remaining == 0 {
                            completed = Some(Type::Tuple(types.into()));
                        } else {
                            frames.push(Frame::Tuple(remaining, types));
                            next_tag = Some(self.byte()?);
                        }
                    }
                    Some(Frame::Struct(name, mut remaining, mut fields, field_name)) => {
                        fields.push((field_name, ty));
                        remaining -= 1;
                        if remaining == 0 {
                            completed = Some(Type::Struct(name, fields.into()));
                        } else {
                            let next_name = self.name()?;
                            frames.push(Frame::Struct(name, remaining, fields, next_name));
                            next_tag = Some(self.byte()?);
                        }
                    }
                }
            }
        }
    }

    /// Reads a bounded count and returns its decoded `Vec<Type>`.
    ///
    /// # Errors
    ///
    /// Rejects excessive counts or invalid type encodings; may consume input
    /// before an error.
    fn types(&mut self) -> Result<Vec<Type>> {
        let n = self.count(FORMAT_COUNT)?;
        (0..n).map(|_| self.ty()).collect()
    }

    /// Decodes a `Signature` consisting of argument types and an optional result.
    /// The zero result tag denotes absence.
    ///
    /// # Errors
    ///
    /// Rejects malformed or truncated signatures and invalid types. May advance
    /// the cursor on failure.
    fn sig(&mut self) -> Result<Signature> {
        if let Some(tables) = self.tables.clone() {
            let index = self.index()?;
            let bytes = *tables
                .signatures
                .get(index)
                .ok_or("invalid signature table index")?;
            return self.table_signature(bytes, tables);
        }
        self.sig_inline()
    }

    fn table_signature(
        &mut self,
        bytes: &'a [u8],
        tables: Arc<ReadTables<'a>>,
    ) -> Result<Signature> {
        self.charge_expansion(bytes.len())?;
        let mut entry = Reader {
            bytes,
            pos: 0,
            nodes: bytes.len(),
            tables: Some(tables),
            expanded: self.expanded,
            variable_counts: true,
        };
        let result = entry.sig_inline()?;
        if entry.pos != bytes.len() {
            return Err("trailing signature table bytes".into());
        }
        self.expanded = entry.expanded;
        Ok(result)
    }

    fn sig_inline(&mut self) -> Result<Signature> {
        let args = self.types()?;
        let tag = self.byte()?;
        let result = if tag == 0 {
            None
        } else {
            let t = self.ty_tag(tag)?;
            t.validate()?;
            Some(t)
        };
        Ok(Signature { args, result })
    }

    /// Reads a typed `Value`, then validates its canonical representation.
    ///
    /// # Errors
    ///
    /// Rejects invalid types, malformed or oversized bodies, and validation
    /// failures. The cursor may advance before an error.
    fn val(&mut self) -> Result<Value> {
        let t = self.ty()?;
        let v = self.value_body(&t)?;
        v.validate()?;
        Ok(v)
    }

    /// Decodes value payloads using frames rather than recursively calling Rust.
    fn value_body(&mut self, ty: &Type) -> Result<Value> {
        self.value_body_with(ty, usize::MAX, |r, reference| {
            if r.byte()? != 0 {
                return Err("non-null reference literal".into());
            }
            Ok(Value::NullReference(reference.clone()))
        })
    }

    // Inline record storage can be much larger than its serialized body
    // (for example an absent optional with a fixed array payload). Apply the
    // existing decoder expansion/transport budget before allocating it.
    fn record_value(&mut self, ty: &Type, fields: Vec<Value>) -> Result<Value> {
        Value::record_with_storage_budget(ty.clone(), fields, &mut self.expanded)
    }

    fn value_body_with(
        &mut self,
        ty: &Type,
        mut remaining_nodes: usize,
        mut reference_leaf: impl FnMut(&mut Self, &ReferenceType) -> Result<Value>,
    ) -> Result<Value> {
        struct Frame<'a> {
            ty: &'a Type,
            count: usize,
            values: Vec<Value>,
        }
        fn child_type(ty: &Type, index: usize) -> &Type {
            match ty {
                Type::Tuple(types) => &types[index],
                Type::Array(_, element) | Type::Slice(element) | Type::Optional(element) => element,
                Type::Struct(_, fields) => &fields[index].1,
                Type::Map(key, value) => {
                    if index % 2 == 0 {
                        key
                    } else {
                        value
                    }
                }
                _ => unreachable!("aggregate child type"),
            }
        }
        let mut frames = Vec::<Frame<'_>>::new();
        let mut next_type = Some(ty);
        let mut completed: Option<Value> = None;
        loop {
            if let Some(t) = next_type.take() {
                self.charge_node()?;
                remaining_nodes = remaining_nodes.checked_sub(1).ok_or("value node limit")?;
                if let Some(value) = resource_section::read_literal(self, t)? {
                    completed = Some(value);
                } else {
                    match t {
                        Type::Reference(reference) => {
                            completed = Some(reference_leaf(self, reference)?)
                        }
                        Type::Int => {
                            completed = Some(Value::Int(i64::from_le_bytes(
                                self.take(8)?.try_into().map_err(|_| "i64")?,
                            )))
                        }
                        Type::Byte => completed = Some(Value::Byte(self.byte()?)),
                        Type::Enum(_, base, _) => {
                            let number = if *base == EnumBase::Byte {
                                i64::from(self.byte()?)
                            } else {
                                i64::from_le_bytes(
                                    self.take(8)?.try_into().map_err(|_| "enum int")?,
                                )
                            };
                            completed = Some(Value::enum_value(t.clone(), number)?);
                        }
                        Type::Float(w) => {
                            completed = Some(crate::float::from_bytes(
                                *w,
                                self.take(w.bytes())?.to_vec(),
                            )?)
                        }
                        Type::Float64 => {
                            completed = Some(Value::Float64(u64::from_le_bytes(
                                self.take(8)?.try_into().map_err(|_| "float64")?,
                            )))
                        }
                        Type::Bool => completed = Some(Value::Bool(self.boolean()?)),
                        Type::String => {
                            let len = self.count(FORMAT_COUNT)?;
                            completed = Some(Value::text(
                                std::str::from_utf8(self.take(len)?).map_err(|_| "string utf8")?,
                            )?);
                        }
                        Type::Error => {
                            let value = if self.boolean()? {
                                let len = self.count(FORMAT_COUNT)?;
                                Some(Arc::from(
                                    std::str::from_utf8(self.take(len)?)
                                        .map_err(|_| "error utf8")?,
                                ))
                            } else {
                                None
                            };
                            completed = Some(Value::Error(value));
                        }
                        Type::Tuple(types) => {
                            let count = self.count(FORMAT_COUNT)?;
                            if count != types.len() {
                                return Err("tuple length".into());
                            }
                            if count == 0 {
                                completed = Some(Value::Tuple(t.clone(), Vec::new().into()));
                            } else {
                                frames.push(Frame {
                                    ty: t,
                                    count,
                                    values: Vec::new(),
                                });
                                next_type = Some(child_type(t, 0));
                            }
                        }
                        Type::Array(len, _) => {
                            let count = self.count(FORMAT_COUNT)?;
                            if count as u64 != *len {
                                return Err("array length".into());
                            }
                            if count == 0 {
                                completed = Some(Value::Sequence(t.clone(), Vec::new().into()));
                            } else {
                                frames.push(Frame {
                                    ty: t,
                                    count,
                                    values: Vec::new(),
                                });
                                next_type = Some(child_type(t, 0));
                            }
                        }
                        Type::Slice(_) => {
                            let count = self.count(FORMAT_COUNT)?;
                            if count == 0 {
                                completed = Some(Value::Sequence(t.clone(), Vec::new().into()));
                            } else {
                                frames.push(Frame {
                                    ty: t,
                                    count,
                                    values: Vec::new(),
                                });
                                next_type = Some(child_type(t, 0));
                            }
                        }
                        Type::Struct(_, fields) => {
                            let count = self.count(FORMAT_COUNT)?;
                            if count != fields.len() {
                                return Err("struct length".into());
                            }
                            if count == 0 {
                                completed = Some(self.record_value(t, Vec::new())?);
                            } else {
                                frames.push(Frame {
                                    ty: t,
                                    count,
                                    values: Vec::new(),
                                });
                                next_type = Some(child_type(t, 0));
                            }
                        }
                        Type::Map(_, _) => {
                            let count = self.count(FORMAT_COUNT)?;
                            if count == 0 {
                                completed = Some(Value::Map(t.clone(), Vec::new().into()));
                            } else {
                                frames.push(Frame {
                                    ty: t,
                                    count: count * 2,
                                    values: Vec::new(),
                                });
                                next_type = Some(child_type(t, 0));
                            }
                        }
                        Type::Optional(_) => {
                            if !self.boolean()? {
                                completed = Some(Value::Optional(t.clone(), None));
                            } else {
                                frames.push(Frame {
                                    ty: t,
                                    count: 1,
                                    values: Vec::new(),
                                });
                                next_type = Some(child_type(t, 0));
                            }
                        }
                    }
                }
            }
            if let Some(value) = completed.take() {
                match frames.pop() {
                    None => return Ok(value),
                    Some(mut frame) => {
                        frame.values.push(value);
                        if frame.values.len() < frame.count {
                            next_type = Some(child_type(frame.ty, frame.values.len()));
                            frames.push(frame);
                        } else {
                            completed = Some(match frame.ty {
                                Type::Tuple(_) => {
                                    Value::Tuple(frame.ty.clone(), frame.values.into())
                                }
                                Type::Array(..) | Type::Slice(..) => {
                                    Value::Sequence(frame.ty.clone(), frame.values.into())
                                }
                                Type::Struct(..) => self.record_value(frame.ty, frame.values)?,
                                Type::Map(..) => {
                                    let mut pairs = Vec::new();
                                    let mut values = frame.values.into_iter();
                                    while let Some(key) = values.next() {
                                        pairs.push((key, values.next().ok_or("map pair")?));
                                    }
                                    Value::Map(frame.ty.clone(), pairs.into())
                                }
                                Type::Optional(..) => Value::Optional(
                                    frame.ty.clone(),
                                    Some(Arc::new(frame.values.pop().ok_or("optional payload")?)),
                                ),
                                _ => unreachable!("aggregate frame"),
                            });
                        }
                    }
                }
            }
        }
    }

    /// An index or jump target. The verifier compares it with what it addresses.
    fn operand_index(&mut self) -> Result<u64> {
        Ok(self.count(FORMAT_COUNT)? as u64)
    }

    /// Decodes the next opcode and its operands into an `Op`.
    ///
    /// # Errors
    ///
    /// Rejects unknown opcodes or malformed/truncated operands. May advance the
    /// cursor on failure.
    fn op(&mut self) -> Result<Op> {
        self.charge_node()?;
        use Op::*;
        let tag = self.byte()?;
        Ok(match tag {
            0 => Const(self.val()?),
            1 => LoadLocal(self.operand_index()?),
            2 => StoreLocal(self.operand_index()?),
            3 => LoadState(self.operand_index()?),
            4 => StoreState(self.operand_index()?),
            5 => Add(self.ty()?),
            6 => Sub(self.ty()?),
            7 => Mul(self.ty()?),
            8 => Div(self.ty()?),
            9 => Rem(self.ty()?),
            10 => Neg(self.ty()?),
            11 => Eq(self.ty()?),
            12 => Lt(self.ty()?),
            13 => Le(self.ty()?),
            14 => Not,
            15 => And,
            16 => Or,
            17 => Call(self.id()?),
            18 => CallImport(self.id()?),
            19 => Jump(self.operand_index()?),
            20 => {
                let other = self.operand_index()?;
                match other.cmp(&BLOCK_MARKER) {
                    std::cmp::Ordering::Less => JumpFalse(other),
                    std::cmp::Ordering::Equal => {
                        JumpFalseBlock(self.operand_index()?, self.operand_index()?)
                    }
                    std::cmp::Ordering::Greater => JumpFalse(other - 1),
                }
            }
            21 => Pop,
            22 => Return,
            23 => CallHost(self.id()?),
            24 => ToText,
            25 => Concat,
            26 => Make(self.ty()?, self.operand_index()?),
            27 => Field(self.operand_index()?),
            28 => SetField(self.operand_index()?),
            29 => Index,
            30 => Len,
            31 => Append,
            32 => SetIndex,
            33 => RemoveKey,
            34 => IsSome,
            35 => UnwrapOr,
            36 => Unwrap,
            37 => Slice,
            38 => AwaitCall(self.id()?),
            39 => AwaitHost(self.id()?),
            40 => AwaitImport(self.id()?),
            41 => DeferCall(self.id()?),
            42 => DeferImport(self.id()?),
            43 => ErrorNew,
            44 => ErrorMessage,
            46 => Convert(self.ty()?),
            47 => RangeKey,
            48 => RangeValue,
            49 => LoopEnter,
            50 => LoopBack(self.operand_index()?),
            51 => Emit(self.id()?),
            53 => ScheduleTimer(self.id()?),
            54 => CancelTimer(self.id()?),
            55 => CancelTask(self.id()?),
            56 => ContextCreate(self.id()?),
            57 => ContextLoad(self.operand_index()?),
            58 => ContextStore(self.operand_index()?),
            59 => RefEqual,
            60 => FunctionRef(self.id()?),
            61 => FunctionRefImport(self.id()?),
            62 => ContextFunctionRef(self.id()?),
            63 => CallIndirect,
            64 => AwaitIndirect,
            65 => CallContext(self.id()?),
            66 => AwaitContext(self.id()?),
            67 => VStackCreate(self.id()?),
            68 => VStackSetBudget,
            69 => VStackStart,
            70 => VStackStatus,
            71 => VStackCancel,
            72 => VStackYield,
            73 => VStackSuspend,
            74 => VStackResume,
            75 => VStackJoin,
            76 => VStackFunctionRef(self.id()?),
            77 => SubscribeHost(
                HostEvent {
                    id: self.id()?,
                    alias: self.path()?,
                    name: self.name()?,
                    args: self.types()?,
                },
                self.id()?,
            ),
            78 => UnsubscribeHost,
            79 | 80 => {
                let contract = NsiFunction {
                    symbol: self.nsi_symbol()?,
                    asynchronous: self.boolean()?,
                    signature: self.sig()?,
                };
                if tag == 79 {
                    CallNSI(contract)
                } else {
                    AwaitNSI(contract)
                }
            }
            81 => SubscribeNSI(
                NsiEvent {
                    symbol: self.nsi_symbol()?,
                    args: self.types()?,
                },
                self.id()?,
            ),
            82 => UnsubscribeNSI,
            83 => {
                let id = self.u16()?;
                let len = self.count(usize::MAX)?;
                Feature(id, self.take(len)?.to_vec())
            }
            84 => {
                let target = match self.byte()? {
                    0 => RestrictionTarget::Opcode(self.byte()?),
                    1 => RestrictionTarget::Feature(self.u16()?),
                    _ => return Err("invalid restriction target kind".into()),
                };
                target.validate()?;
                let mode = match self.byte()? {
                    0 => RestrictionMode::Skip,
                    1 => RestrictionMode::Trap,
                    _ => return Err("invalid restriction mode".into()),
                };
                RestrictOpcode(target, mode)
            }
            info::OPCODE => Info(info::InfoQuery::from_id(self.byte()?)?),
            86 => HasChunk,
            87 => ReadChunk,
            88 => JitMark,
            89 => JitEnd,
            90 => TakeLocal(self.operand_index()?),
            91 => TakeIndex,
            _ => return Err("unknown opcode".into()),
        })
    }
    fn nsi_symbol(&mut self) -> Result<NsiSymbol> {
        Ok(NsiSymbol {
            manufacturer: self.id()?,
            namespace: self.id()?,
            name: self.name()?,
            version: read_symbol_version(self)?,
        })
    }
}

fn write_version(w: &mut Writer, version: LibraryVersion) {
    for value in [version.major, version.minor, version.patch] {
        w.0.extend(value.to_le_bytes());
    }
}

fn read_version(r: &mut Reader<'_>) -> Result<LibraryVersion> {
    fn part(r: &mut Reader<'_>) -> Result<u64> {
        Ok(u64::from_le_bytes(
            r.take(8)?.try_into().map_err(|_| "version field")?,
        ))
    }
    Ok(LibraryVersion {
        major: part(r)?,
        minor: part(r)?,
        patch: part(r)?,
    })
}

fn write_symbol_version(w: &mut Writer, version: SymbolVersion) {
    w.0.extend(version.major.to_le_bytes());
    w.0.extend(version.minor.to_le_bytes());
}

fn read_symbol_version(r: &mut Reader<'_>) -> Result<SymbolVersion> {
    let major = u64::from_le_bytes(r.take(8)?.try_into().map_err(|_| "symbol version field")?);
    let minor = u64::from_le_bytes(r.take(8)?.try_into().map_err(|_| "symbol version field")?);
    Ok(SymbolVersion { major, minor })
}

/// Canonicalize nested descriptor identities without recursive Rust traversal.
/// Reuse the checked iterative wire codec rather than a second type walker.
pub(crate) fn qualify_type(ty: &Type, module: Option<&str>) -> Result<Type> {
    if module.is_none() || !ty.contains_reference() {
        return Ok(ty.clone());
    }
    let mut w = Writer::message(Vec::new());
    w.ty_qualified(ty, module);
    Reader::raw(&w.0).ty()
}

// Linked modules contain only verified literal values at this point. Reuse
// the iterative value codec to qualify nested null references without touching
// live handles, allocating new identities, or changing the on-disk format.
pub(crate) fn qualify_literal(value: &Value, module: Option<&str>) -> Result<Value> {
    let ty = value.ty();
    if module.is_none() || !ty.contains_reference() {
        return Ok(value.clone());
    }
    value.validate_literal()?;
    let ty = qualify_type(&ty, module)?;
    let mut w = Writer::message(Vec::new());
    w.value_body(value)?;
    Reader::raw(&w.0).value_body(&ty)
}

#[doc(hidden)]
pub fn qualify_signature(sig: &Signature, module: Option<&str>) -> Result<Signature> {
    Ok(Signature {
        args: sig
            .args
            .iter()
            .map(|t| qualify_type(t, module))
            .collect::<Result<Vec<_>>>()?,
        result: sig
            .result
            .as_ref()
            .map(|t| qualify_type(t, module))
            .transpose()?,
    })
}

fn write_descriptor_contracts(w: &mut Writer, contracts: &[DescriptorContract]) -> Result<()> {
    w.count(contracts.len())?;
    for c in contracts {
        w.path(
            c.identity
                .module
                .as_deref()
                .ok_or("missing contract module")?,
        )?;
        w.name(&c.identity.name)?;
        write_symbol_version(w, c.identity.version);
        w.byte(c.entry.is_some() as u8);
        if let Some(entry) = c.entry {
            w.id(entry);
        }
        w.count(c.slots.len())?;
        for slot in &c.slots {
            w.name(&slot.name)?;
            w.ty(&slot.ty);
            w.byte((slot.read == Visibility::Public) as u8);
            w.byte((slot.write == Visibility::Public) as u8);
        }
        w.count(c.members.len())?;
        for member in &c.members {
            w.id(member.target);
            w.byte((member.visibility == Visibility::Public) as u8);
            w.byte(member.asynchronous as u8);
            w.sig(&member.signature)?;
        }
    }
    Ok(())
}

fn read_descriptor_contracts(r: &mut Reader<'_>) -> Result<Vec<DescriptorContract>> {
    let mut contracts = Vec::new();
    for _ in 0..r.count(FORMAT_COUNT)? {
        r.charge_node()?;
        let identity = DescriptorRef {
            module: Some(r.path()?),
            name: r.name()?,
            version: read_symbol_version(r)?,
        };
        let entry = if r.boolean()? { Some(r.id()?) } else { None };
        let mut slots = Vec::new();
        for _ in 0..r.count(FORMAT_COUNT)? {
            r.charge_node()?;
            slots.push(ContextSlot {
                name: r.name()?,
                ty: r.ty()?,
                read: read_visibility(r)?,
                write: read_visibility(r)?,
            });
        }
        let mut members = Vec::new();
        for _ in 0..r.count(FORMAT_COUNT)? {
            r.charge_node()?;
            members.push(MemberContract {
                target: r.id()?,
                visibility: read_visibility(r)?,
                asynchronous: r.boolean()?,
                signature: r.sig()?,
            });
        }
        contracts.push(DescriptorContract {
            identity,
            slots,
            members,
            entry,
        });
    }
    Ok(contracts)
}

/// Encodes the existing linking contracts into a separately bounded section.
fn encode_linking(w: &mut Writer, m: &Module) -> Result<()> {
    w.byte(m.identity.is_some() as u8);
    if let Some(path) = &m.identity {
        w.path(path)?;
    }
    w.byte(m.library_version.is_some() as u8);
    if let Some(version) = m.library_version {
        write_version(w, version);
    }
    w.count(m.function_exports.len())?;
    for e in &m.function_exports {
        w.name(&e.name)?;
        write_symbol_version(w, e.version);
        w.id(e.target);
        w.byte(e.default as u8);
        w.byte(e.asynchronous as u8);
        w.sig(&e.signature)?;
    }
    w.count(m.type_exports.len())?;
    for c in &m.type_exports {
        write_type_contract(w, c)?;
    }
    w.count(m.type_imports.len())?;
    for i in &m.type_imports {
        w.path(&i.path)?;
        write_type_contract(w, &i.contract)?;
    }
    w.count(m.dependencies.len())?;
    for path in &m.dependencies {
        w.path(path)?;
        write_version(
            w,
            *m.dependency_versions
                .get(path)
                .ok_or("missing dependency version")?,
        );
    }
    w.count(m.imports.len())?;
    for i in &m.imports {
        w.id(i.id);
        w.id(i.target);
        w.byte(i.asynchronous as u8);
        w.path(&i.alias)?;
        w.name(&i.symbol)?;
        w.byte(i.symbol_version.is_some() as u8);
        if let Some(version) = i.symbol_version {
            write_symbol_version(w, version);
        }
        w.sig(&i.signature)?;
    }
    write_descriptor_contracts(w, &crate::execution::descriptor_exports(m)?)?;
    write_descriptor_contracts(w, &m.execution.imports)?;
    Ok(())
}

fn write_hosts(w: &mut Writer, hosts: &[HostFunction]) -> Result<()> {
    w.count(hosts.len())?;
    for h in hosts {
        w.id(h.id);
        w.path(&h.alias)?;
        w.name(&h.name)?;
        w.sig(&h.signature)?;
    }
    Ok(())
}

fn read_hosts(r: &mut Reader<'_>) -> Result<Vec<HostFunction>> {
    let mut hosts = Vec::new();
    for _ in 0..r.count(FORMAT_COUNT)? {
        hosts.push(HostFunction {
            id: r.id()?,
            alias: r.path()?,
            name: r.name()?,
            signature: r.sig()?,
        });
    }
    Ok(hosts)
}

// The separate execution section does not alter any
// existing function, value or instruction encoding.
fn write_members(w: &mut Writer, members: &[ContextMember]) -> Result<()> {
    w.count(members.len())?;
    for member in members {
        w.id(member.target);
        w.byte((member.visibility == Visibility::Public) as u8);
    }
    Ok(())
}

// Shared execution metadata encoding. NXBF uses explicit counts and presence
// markers; the existing container path remains in use until its replacement.
fn encode_execution_fields(w: &mut Writer, execution: &ExecutionDescriptors) -> Result<()> {
    w.count(execution.contexts.len())?;
    for d in &execution.contexts {
        w.id(d.id);
        w.name(&d.name)?;
        write_symbol_version(w, d.version);
        w.count(d.slots.len())?;
        for slot in &d.slots {
            w.name(&slot.name)?;
            w.ty(&slot.ty);
            w.byte((slot.read == Visibility::Public) as u8);
            w.byte((slot.write == Visibility::Public) as u8);
        }
        write_members(w, &d.members)?;
    }
    w.count(execution.vstacks.len())?;
    for d in &execution.vstacks {
        w.id(d.id);
        w.name(&d.name)?;
        write_symbol_version(w, d.version);
        w.id(d.entry);
        write_members(w, &d.members)?;
    }
    {
        w.count(execution.events.len())?;
        for event in &execution.events {
            w.id(event.id);
            w.name(&event.name)?;
            if let Some(path) = &event.source {
                w.byte(2);
                w.path(path)?;
            } else {
                w.byte(event.exported as u8);
            }
            w.sig(&Signature {
                args: event.args.clone(),
                result: None,
            })?;
            w.count(event.handlers.len())?;
            for id in &event.handlers {
                w.id(*id);
            }
        }
    }
    {
        w.count(execution.struct_events.len())?;
        for group in &execution.struct_events {
            w.ty(&group.owner);
            w.count(group.events.len())?;
            for event in &group.events {
                w.name(&event.name)?;
                w.byte(event.exported as u8);
                w.sig(&Signature {
                    args: event.args.clone(),
                    result: None,
                })?;
            }
        }
    }
    let specializations = execution
        .struct_events
        .iter()
        .enumerate()
        .filter_map(|(i, group)| group.specialization.as_ref().map(|s| (i, s)))
        .collect::<Vec<_>>();
    {
        w.count(specializations.len())?;
        for (i, s) in specializations {
            w.index(i);
            w.name(&s.template)?;
            w.types(&s.args)?;
        }
    }
    {
        w.count(execution.disabled_features.len())?;
        for name in &execution.disabled_features {
            w.count(name.len())?;
            w.0.extend_from_slice(name.as_bytes());
        }
    }
    {
        w.count(execution.loop_regions.len())?;
        for region in &execution.loop_regions {
            w.id(region.function);
            w.index(region.entry as usize);
            w.index(region.end as usize);
            w.byte(region.kind as u8);
        }
    }
    w.byte(execution.source_features.is_some() as u8);
    if let Some(mask) = execution.source_features {
        w.byte(mask);
    }
    Ok(())
}

fn read_visibility(r: &mut Reader<'_>) -> Result<Visibility> {
    Ok(if r.boolean()? {
        Visibility::Public
    } else {
        Visibility::Private
    })
}

fn read_members(r: &mut Reader<'_>, max: usize) -> Result<Vec<ContextMember>> {
    let mut members = Vec::new();
    for _ in 0..r.count(max)? {
        r.charge_node()?;
        members.push(ContextMember {
            target: r.id()?,
            visibility: read_visibility(r)?,
        });
    }
    Ok(members)
}

fn decode_execution_fields(section: &mut Reader<'_>) -> Result<ExecutionDescriptors> {
    let max = usize::MAX;
    let mut contexts = Vec::new();
    for _ in 0..section.count(max)? {
        section.charge_node()?;
        let id = section.id()?;
        let name = section.name()?;
        let version = read_symbol_version(section)?;
        let mut slots = Vec::new();
        for _ in 0..section.count(max)? {
            section.charge_node()?;
            slots.push(ContextSlot {
                name: section.name()?,
                ty: section.ty()?,
                read: read_visibility(section)?,
                write: read_visibility(section)?,
            });
        }
        contexts.push(ContextDescriptor {
            id,
            name,
            version,
            slots,
            members: read_members(section, max)?,
        });
    }
    let mut vstacks = Vec::new();
    for _ in 0..section.count(max)? {
        section.charge_node()?;
        vstacks.push(VStackDescriptor {
            id: section.id()?,
            name: section.name()?,
            version: read_symbol_version(section)?,
            entry: section.id()?,
            members: read_members(section, max)?,
        });
    }
    let mut events = Vec::new();
    {
        let count = section.count(max)?;
        for _ in 0..count {
            section.charge_node()?;
            let id = section.id()?;
            let name = section.name()?;
            let (source, exported) = match section.byte()? {
                0 => (None, false),
                1 => (None, true),
                2 => (Some(section.path()?), false),
                _ => return Err("invalid module event visibility".into()),
            };
            let signature = section.sig()?;
            if signature.result.is_some() {
                return Err("module event result type".into());
            }
            let mut handlers = Vec::new();
            for _ in 0..section.count(max)? {
                section.charge_node()?;
                handlers.push(section.id()?);
            }
            events.push(ModuleEvent {
                id,
                name,
                source,
                exported,
                args: signature.args,
                handlers,
            });
        }
    }
    let mut struct_events = Vec::new();
    {
        let count = section.count(max)?;
        for _ in 0..count {
            section.charge_node()?;
            let owner = section.ty()?;
            let count = section.count(max)?;
            // Empty groups are permitted only for imported owners; the verifier
            // checks the associated type contract after decoding.
            let mut events = Vec::new();
            for _ in 0..count {
                section.charge_node()?;
                let name = section.name()?;
                let exported = section.boolean()?;
                let signature = section.sig()?;
                if signature.result.is_some() {
                    return Err("struct event result type".into());
                }
                events.push(StructEvent {
                    name,
                    exported,
                    args: signature.args,
                });
            }
            struct_events.push(StructEvents {
                owner,
                events,
                specialization: None,
            });
        }
    }
    {
        let count = section.count(struct_events.len())?;
        let mut previous = None;
        for _ in 0..count {
            section.charge_node()?;
            let index = section.index()?;
            if previous.is_some_and(|i| index <= i) {
                return Err("unordered struct event specializations".into());
            }
            previous = Some(index);
            let group = struct_events
                .get_mut(index)
                .ok_or("unknown struct event specialization owner")?;
            group.specialization = Some(StructEventSpecialization {
                template: section.name()?,
                args: section.types()?,
            });
        }
    }
    let mut disabled_features = Vec::new();
    {
        let count = section.count(crate::features::CAPABILITIES.len() + info::QUERIES.len())?;
        for _ in 0..count {
            section.charge_node()?;
            let len = section.count(FORMAT_COUNT)?;
            let name = std::str::from_utf8(section.take(len)?)
                .map_err(|_| "invalid compiler profile UTF-8")?;
            disabled_features.push(name.to_owned());
        }
        if crate::features::compiler_profile(&disabled_features)? != disabled_features {
            return Err("unordered or duplicate compiler profile features".into());
        }
    }
    let mut loop_regions = Vec::new();
    {
        let count = section.count(max)?;
        for _ in 0..count {
            section.charge_node()?;
            let function = section.id()?;
            let (entry, end) = (section.operand_index()?, section.operand_index()?);
            loop_regions.push(LoopRegion {
                function,
                entry,
                end,
                kind: LoopKind::decode(section.byte()?)?,
            });
        }
    }
    let has_source_features = section.boolean()?;
    let source_features = if has_source_features {
        let mask = section.byte()?;
        if mask & !crate::features::SOURCE_FEATURE_MASK != 0 {
            return Err("invalid source feature mask".into());
        }
        Some(mask)
    } else {
        None
    };
    Ok(ExecutionDescriptors {
        contexts,
        vstacks,
        events,
        struct_events,
        disabled_features,
        loop_regions,
        source_features,
        ..ExecutionDescriptors::default()
    })
}

/// Encodes a verified module in NXBF.
pub fn encode(m: &Module) -> Result<Vec<u8>> {
    nxbf::encode_module(m)
}

/// Linking metadata can be decoded without allocating function bodies or UI trees.
/// Full module verification is still required before trusting or executing a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkingMetadata {
    pub descriptor_exports: Vec<DescriptorContract>,
    pub descriptor_imports: Vec<DescriptorContract>,
    pub identity: Option<String>,
    pub library_version: Option<LibraryVersion>,
    pub dependency_versions: std::collections::BTreeMap<String, LibraryVersion>,
    pub function_exports: Vec<FunctionExport>,
    pub type_exports: Vec<type_exports::TypeExport>,
    pub type_imports: Vec<type_exports::TypeImport>,
    pub dependencies: Vec<String>,
    pub imports: Vec<Import>,
}

fn decode_linking(r: &mut Reader<'_>) -> Result<LinkingMetadata> {
    let identity = if r.boolean()? { Some(r.path()?) } else { None };
    let library_version = if r.boolean()? {
        Some(read_version(r)?)
    } else {
        None
    };
    let mut function_exports = vec![];
    for _ in 0..r.count(FORMAT_COUNT)? {
        function_exports.push(FunctionExport {
            name: r.name()?,
            version: read_symbol_version(r)?,
            target: r.id()?,
            default: r.boolean()?,
            asynchronous: r.boolean()?,
            signature: r.sig()?,
        });
    }
    let mut type_exports = vec![];
    for _ in 0..r.count(FORMAT_COUNT)? {
        type_exports.push(read_type_contract(r)?);
    }
    let mut type_imports = vec![];
    for _ in 0..r.count(FORMAT_COUNT)? {
        type_imports.push(type_exports::TypeImport {
            path: r.path()?,
            contract: read_type_contract(r)?,
        });
    }
    let mut dependencies = vec![];
    let mut dependency_versions = std::collections::BTreeMap::new();
    for _ in 0..r.count(FORMAT_COUNT)? {
        let path = r.path()?;
        let version = read_version(r)?;
        if dependency_versions.insert(path.clone(), version).is_some() {
            return Err("duplicate dependency".into());
        }
        dependencies.push(path);
    }
    let mut imports = Vec::new();
    for _ in 0..r.count(FORMAT_COUNT)? {
        imports.push(Import {
            id: r.id()?,
            target: r.id()?,
            asynchronous: r.boolean()?,
            alias: r.path()?,
            symbol: r.name()?,
            symbol_version: if r.boolean()? {
                Some(read_symbol_version(r)?)
            } else {
                None
            },
            signature: r.sig()?,
        });
    }
    let descriptor_exports = read_descriptor_contracts(r)?;
    let descriptor_imports = read_descriptor_contracts(r)?;
    Ok(LinkingMetadata {
        identity,
        library_version,
        dependency_versions,
        function_exports,
        type_exports,
        type_imports,
        dependencies,
        imports,
        descriptor_exports,
        descriptor_imports,
    })
}

/// Install the module-wide tables and validate every signature before use.
fn load_linking_tables<'a>(r: &mut Reader<'a>, bytes: &'a [u8]) -> Result<()> {
    r.expanded = crate::limits::table_expansion(bytes.len());
    let tables = tables::decode(bytes)?;
    let tables = Arc::new(tables);
    for &entry in &tables.signatures {
        r.table_signature(entry, tables.clone())?;
    }
    r.tables = Some(tables);
    Ok(())
}

/// Reads the container header and linking metadata. This does not verify the
/// executable body or certify that the complete file is valid.
pub fn read_linking_metadata(bytes: &[u8]) -> Result<(Language, bool, LinkingMetadata)> {
    nxbf::read_linking_metadata(bytes)
}

/// Decodes and verifies `bytes` (`&[u8]`) as a `Module`.
/// Rejects trailing bytes so a successful decode accounts for all input.
///
/// # Errors
///
/// Returns an error for an invalid header, unsupported profile, malformed
/// sections, invalid values, resource-limit violations, or verification failure.
pub fn decode(bytes: &[u8]) -> Result<Module> {
    nxbf::decode_verified(bytes)
}

/// Appends a typed encoding of `v` (`&Value`) to `out` (`&mut Vec<u8>`).
/// Returns `()` and assumes the value is a validated serializable literal before encoding.
#[doc(hidden)]
pub fn append_value(out: &mut Vec<u8>, v: &Value) {
    let mut w = Writer::message(std::mem::take(out));
    w.val(v).expect("validated literal encoding");
    *out = w.0;
}

/// Appends a value as native service and display modules expect it: like
/// [`append_value`], with 16-bit counts as long as they suffice.
#[doc(hidden)]
pub fn append_native_value(out: &mut Vec<u8>, v: &Value) {
    let mut w = Writer::descriptor(std::mem::take(out));
    w.val(v).expect("validated literal encoding");
    *out = w.0;
}

/// Reads values in the form of [`append_native_value`].
#[cfg(any(feature = "runtime", target_arch = "wasm32", test))]
#[doc(hidden)]
pub fn read_native_values(bytes: &[u8]) -> Result<Vec<Value>> {
    read_all_values(Reader::descriptor(bytes), usize::MAX)
}
#[cfg(any(feature = "runtime", target_arch = "wasm32", test))]
/// Reads a sequence of typed values from `bytes` (`&[u8]`) until EOF.
/// Returns a `Vec<Value>` bounded by `FORMAT_COUNT`.
///
/// # Errors
///
/// Rejects malformed values, truncated payloads, and excessive argument counts.
#[doc(hidden)]
pub fn read_values(bytes: &[u8]) -> Result<Vec<Value>> {
    read_values_with_storage_budget(bytes, usize::MAX)
}

#[cfg(any(feature = "runtime", target_arch = "wasm32", test))]
pub(crate) fn read_values_with_storage_budget(
    bytes: &[u8],
    storage_budget: usize,
) -> Result<Vec<Value>> {
    read_all_values(Reader::raw(bytes), storage_budget)
}

#[cfg(any(feature = "runtime", target_arch = "wasm32", test))]
fn read_all_values(mut r: Reader<'_>, storage_budget: usize) -> Result<Vec<Value>> {
    r.expanded = crate::limits::HOST_PAYLOAD_BYTES.min(storage_budget);
    let mut values = vec![];
    while r.pos < r.bytes.len() {
        let value = r.val()?;
        if value.ty().contains_reference() {
            return Err("execution references cannot cross the host boundary".into());
        }
        values.push(value);
    }
    Ok(values)
}

/// Writes a count and identifiers from `ids` (`&[Id]`) into `w` (`&mut Writer`).
/// Returns `Ok(())` after appending the list.
///
/// # Errors
///
/// Every list can be encoded.
fn write_ids(w: &mut Writer, ids: &[Id]) -> Result<()> {
    w.count(ids.len())?;
    for &id in ids {
        w.id(id);
    }
    Ok(())
}

/// Reads a list of identifiers from `r` (`&mut Reader<'_>`), bounded by
/// `max` (`usize`). Returns `Vec<Id>`.
///
/// # Errors
///
/// Rejects excessive counts and invalid or truncated IDs; may consume bytes
/// before failing.
fn read_ids(r: &mut Reader<'_>, max: usize) -> Result<Vec<Id>> {
    let n = r.count(max)?;
    (0..n).map(|_| r.id()).collect()
}

/// Serializes UI `nodes` (`&[ui::Node]`) into `w` (`&mut Writer`), including
/// parent/slot pairs, node kinds, bindings, listeners, and guards.
/// Returns `Ok(())` when the list is written.
///
/// # Errors
///
/// Rejects inconsistent parent/slot pairs or unrepresentable counts. May
/// partially extend the writer before failure.
fn write_nodes(w: &mut Writer, nodes: &[ui::Node]) -> Result<()> {
    w.count(nodes.len())?;
    for n in nodes {
        w.id(n.component);
        w.byte(n.sensitive as u8);
        match (n.parent, n.slot) {
            (Some(p), Some(s)) => {
                w.byte(1);
                w.count(p as usize)?;
                w.id(s);
            }
            (None, None) => w.byte(0),
            _ => return Err("invalid parent".into()),
        }
        match &n.kind {
            ui::NodeKind::Host => w.byte(0),
            ui::NodeKind::Custom => w.byte(1),
            ui::NodeKind::If(i) => {
                w.byte(2);
                w.id(*i);
            }
            ui::NodeKind::Else => w.byte(3),
            ui::NodeKind::For { source, key } => {
                w.byte(4);
                w.id(*source);
                w.id(*key);
            }
            ui::NodeKind::Outlet(i) => {
                w.byte(5);
                w.id(*i);
            }
        }
        w.count(n.bindings.len())?;
        for b in &n.bindings {
            w.id(b.property);
            w.id(b.function);
        }
        w.count(n.listeners.len())?;
        for e in &n.listeners {
            w.id(e.event);
            w.id(e.handler);
            w.byte(e.arguments.is_some() as u8);
            if let Some(ids) = &e.arguments {
                write_ids(w, ids)?;
            }
            w.count(e.guards.len())?;
            for (id, yes) in &e.guards {
                w.id(*id);
                w.byte(*yes as u8);
            }
        }
    }
    Ok(())
}

/// Decodes a bounded UI node list from `r` (`&mut Reader<'_>`).
/// Returns `Vec<ui::Node>` with bindings and listeners. The shared structural
/// budget covers nodes and members; per-node verification guards remain.
///
/// # Errors
///
/// Rejects invalid kinds, malformed fields, truncated data, and exceeded
/// limits. The cursor may advance on failure.
fn read_nodes(r: &mut Reader<'_>) -> Result<Vec<ui::Node>> {
    let mut nodes = vec![];
    for _ in 0..r.count(FORMAT_COUNT)? {
        r.charge_node()?;
        let component = r.id()?;
        let sensitive = r.boolean()?;
        let (parent, slot) = if r.boolean()? {
            (Some(r.operand_index()?), Some(r.id()?))
        } else {
            (None, None)
        };
        let kind = match r.byte()? {
            0 => ui::NodeKind::Host,
            1 => ui::NodeKind::Custom,
            2 => ui::NodeKind::If(r.id()?),
            3 => ui::NodeKind::Else,
            4 => ui::NodeKind::For {
                source: r.id()?,
                key: r.id()?,
            },
            5 => ui::NodeKind::Outlet(r.id()?),
            _ => return Err("invalid UI node kind".into()),
        };
        let mut bindings = vec![];
        for _ in 0..r.count(FORMAT_COUNT)? {
            r.charge_node()?;
            bindings.push(ui::Binding {
                property: r.id()?,
                function: r.id()?,
            });
        }
        let mut listeners = vec![];
        for _ in 0..r.count(FORMAT_COUNT)? {
            r.charge_node()?;
            listeners.push(ui::Listener {
                event: r.id()?,
                handler: r.id()?,
                arguments: if r.boolean()? {
                    let args = read_ids(r, FORMAT_COUNT)?;
                    Some(args)
                } else {
                    None
                },
                guards: {
                    let mut guards = vec![];
                    for _ in 0..r.count(FORMAT_COUNT)? {
                        guards.push((r.id()?, r.boolean()?));
                    }
                    guards
                },
            });
        }
        nodes.push(ui::Node {
            component,
            sensitive,
            parent,
            slot,
            bindings,
            listeners,
            kind,
        });
    }
    Ok(nodes)
}

/// Writes `timers` (`&[ui::TimerDef]`) to `w` (`&mut Writer`) as a counted
/// list of handler IDs, millisecond intervals, and repeat flags.
/// Returns `Ok(())`.
///
/// # Errors
///
/// Rejects an unrepresentable timer count.
fn write_timers(w: &mut Writer, timers: &[ui::TimerDef]) -> Result<()> {
    w.count(timers.len())?;
    for timer in timers {
        w.id(timer.handler);
        w.0.extend(timer.interval_ms.to_le_bytes());
        w.byte(timer.repeat as u8);
    }
    Ok(())
}

/// Decodes a bounded timer list from `r` (`&mut Reader<'_>`).
/// Returns `Vec<ui::TimerDef>` with handler IDs, intervals, and repeat flags.
///
/// # Errors
///
/// Rejects excess counts, invalid IDs or flags, and truncated fields. May
/// advance the cursor before failure.
fn read_timers(r: &mut Reader<'_>, remaining_callbacks: &mut usize) -> Result<Vec<ui::TimerDef>> {
    // Every declared timer needs a distinct function in this module.
    let count = r.count((*remaining_callbacks).min(FORMAT_COUNT))?;
    *remaining_callbacks -= count;
    let mut out = vec![];
    for _ in 0..count {
        out.push(ui::TimerDef {
            handler: r.id()?,
            interval_ms: u32::from_le_bytes(r.take(4)?.try_into().map_err(|_| "timer interval")?),
            repeat: r.boolean()?,
        });
    }
    Ok(out)
}

/// Appends presence flags and IDs for `hooks` (`&ui::Hooks`) to
/// `w` (`&mut Writer`). Returns `()`.
fn write_hooks(w: &mut Writer, hooks: &ui::Hooks) {
    for hook in hooks {
        w.byte(hook.is_some() as u8);
        if let Some(id) = hook {
            w.id(*id);
        }
    }
}

/// Reads the five optional lifecycle hook IDs from `r` (`&mut Reader<'_>`).
/// Returns `ui::Hooks`.
///
/// # Errors
///
/// Rejects invalid presence flags, invalid IDs, and truncated input. May
/// advance the cursor on failure.
fn read_hooks(r: &mut Reader<'_>) -> Result<ui::Hooks> {
    let mut out = [None; 5];
    for hook in &mut out {
        if r.boolean()? {
            *hook = Some(r.id()?);
        }
    }
    Ok(out)
}

/// Appends optional `view` (`Option<&ui::View>`) to `w` (`&mut Writer`).
/// Encodes the root and component templates, hooks, timers, properties,
/// events, slots, initializers, and bindings. Returns `Ok(())`.
///
/// # Errors
///
/// Rejects invalid encoded names or paths, unrepresentable counts, and
/// invalid node parent pairs. May partially extend the output on failure.
fn write_ui(w: &mut Writer, view: Option<&ui::View>) -> Result<()> {
    // 0 absent, 1 visual, 2 virtual; 3 and 4 are the same two forms followed by
    // the declarations of the host components in use.
    w.byte(match view {
        None => 0,
        Some(v) => 1 + u8::from(v.virtual_root) + 2 * u8::from(!v.host.is_empty()),
    });
    if let Some(v) = view {
        write_hooks(w, &v.hooks);
        write_timers(w, &v.timers)?;
        write_ids(w, &v.computed)?;
        write_nodes(w, &v.nodes)?;
        w.count(v.components.len())?;
        for c in &v.components {
            w.id(c.id);
            w.name(&c.name)?;
            // Bit 0 retains the export flag; bit 1 marks a virtual component.
            w.byte(u8::from(c.exported) | (u8::from(c.virtual_component) << 1));
            write_symbol_version(w, c.version);
            w.byte(c.default as u8);
            w.byte(c.external.is_some() as u8);
            if let Some((path, id)) = &c.external {
                w.path(path)?;
                w.id(*id);
            }
            w.count(c.prop_names.len())?;
            for name in &c.prop_names {
                w.name(name)?;
            }
            w.count(c.slot_names.len())?;
            for name in &c.slot_names {
                w.name(name)?;
            }
            w.count(c.events.len())?;
            for e in &c.events {
                w.id(e.id);
                w.name(&e.name)?;
                w.types(&e.args)?;
            }
            write_hooks(w, &c.hooks);
            write_timers(w, &c.timers)?;
            w.count(c.props.len())?;
            for p in &c.props {
                w.id(p.id);
                w.count(p.state as usize)?;
            }
            write_ids(w, &c.slots)?;
            w.count(c.initializers.len())?;
            for i in &c.initializers {
                w.count(i.state as usize)?;
                w.id(i.function);
            }
            write_ids(w, &c.computed)?;
            write_nodes(w, &c.nodes)?;
        }
        if !v.host.is_empty() {
            write_host_components(w, &v.host)?;
        }
    }
    Ok(())
}

fn write_host_components(w: &mut Writer, components: &[contracts::Component]) -> Result<()> {
    w.count(components.len())?;
    for c in components {
        w.id(c.id);
        w.name(&c.name)?;
        w.count(c.properties.len())?;
        for p in &c.properties {
            w.id(p.id);
            w.name(&p.name)?;
            w.types(std::slice::from_ref(&p.ty))?;
        }
        w.count(c.events.len())?;
        for e in &c.events {
            w.id(e.id);
            w.name(&e.name)?;
            w.types(&e.args)?;
        }
        w.count(c.slots.len())?;
        for x in &c.slots {
            w.id(x.id);
            w.name(&x.name)?;
        }
    }
    Ok(())
}

fn read_host_components(r: &mut Reader<'_>) -> Result<Vec<contracts::Component>> {
    let mut components = vec![];
    for _ in 0..r.count(FORMAT_COUNT)? {
        r.charge_node()?;
        let id = r.id()?;
        let name = r.name()?;
        let mut properties = vec![];
        for _ in 0..r.count(FORMAT_COUNT)? {
            let id = r.id()?;
            let name = r.name()?;
            let [ty] = <[Type; 1]>::try_from(r.types()?)
                .map_err(|_| "host property needs exactly one type")?;
            properties.push(contracts::Property { id, name, ty });
        }
        let mut events = vec![];
        for _ in 0..r.count(FORMAT_COUNT)? {
            events.push(contracts::Event {
                id: r.id()?,
                name: r.name()?,
                args: r.types()?,
            });
        }
        let mut slots = vec![];
        for _ in 0..r.count(FORMAT_COUNT)? {
            slots.push(contracts::Slot {
                id: r.id()?,
                name: r.name()?,
            });
        }
        components.push(contracts::Component {
            id,
            name,
            properties,
            events,
            slots,
        });
    }
    Ok(components)
}

/// Reads the optional UI section from `r` (`&mut Reader<'_>`).
/// Returns `None` for an absent view or `Some(ui::View)` for a decoded view.
///
/// # Errors
///
/// Rejects malformed or truncated fields and excessive counts, including
/// the shared structural budget. May advance the cursor on failure.
fn read_ui(r: &mut Reader<'_>, mut remaining_callbacks: usize) -> Result<Option<ui::View>> {
    let (virtual_root, declares_host) = match r.byte()? {
        0 => return Ok(None),
        1 => (false, false),
        2 => (true, false),
        3 => (false, true),
        4 => (true, true),
        _ => return Err("invalid UI presence flag".into()),
    };
    let hooks = read_hooks(r)?;
    let timers = read_timers(r, &mut remaining_callbacks)?;
    // Computed IDs, like timer handlers, refer to distinct module functions.
    let computed = read_ids(r, remaining_callbacks)?;
    remaining_callbacks -= computed.len();
    let nodes = read_nodes(r)?;
    let mut components = vec![];
    for _ in 0..r.count(FORMAT_COUNT)? {
        r.charge_node()?;
        let id = r.id()?;
        let name = r.name()?;
        let flags = r.byte()?;
        if flags > 3 {
            return Err("invalid component flags".into());
        }
        let exported = flags & 1 != 0;
        let virtual_component = flags & 2 != 0;
        let version = read_symbol_version(r)?;
        let default = r.boolean()?;
        let external = if r.boolean()? {
            Some((r.path()?, r.id()?))
        } else {
            None
        };
        let mut prop_names = vec![];
        for _ in 0..r.count(FORMAT_COUNT)? {
            prop_names.push(r.name()?);
        }
        let mut slot_names = vec![];
        for _ in 0..r.count(FORMAT_COUNT)? {
            slot_names.push(r.name()?);
        }
        let mut events = vec![];
        for _ in 0..r.count(FORMAT_COUNT)? {
            events.push(ui::EventDef {
                id: r.id()?,
                name: r.name()?,
                args: r.types()?,
            });
        }
        let component_hooks = read_hooks(r)?;
        let component_timers = read_timers(r, &mut remaining_callbacks)?;
        let mut props = vec![];
        for _ in 0..r.count(FORMAT_COUNT)? {
            props.push(ui::PropDef {
                id: r.id()?,
                state: r.operand_index()?,
            });
        }
        let slots = read_ids(r, FORMAT_COUNT)?;
        let mut initializers = vec![];
        for _ in 0..r.count(FORMAT_COUNT)? {
            initializers.push(ui::Initializer {
                state: r.operand_index()?,
                function: r.id()?,
            });
        }
        let computed = read_ids(r, remaining_callbacks)?;
        remaining_callbacks -= computed.len();
        let nodes = read_nodes(r)?;
        components.push(ui::ComponentDef {
            virtual_component,
            id,
            name,
            exported,
            version,
            default,
            external,
            prop_names,
            slot_names,
            events,
            props,
            slots,
            initializers,
            computed,
            nodes,
            hooks: component_hooks,
            timers: component_timers,
        });
    }
    let host = if declares_host {
        read_host_components(r)?
    } else {
        vec![]
    };
    if declares_host && host.is_empty() {
        return Err("invalid UI presence flag".into());
    }
    Ok(Some(ui::View {
        virtual_root,
        nodes,
        computed,
        components,
        hooks,
        timers,
        host,
    }))
}

/// Returns a deterministic hexadecimal `String` key for `types` (`&[Type]`)
/// by serializing each type in order. Assumes encodable type metadata.
#[doc(hidden)]
pub fn type_key(types: &[Type]) -> String {
    let mut w = Writer::descriptor(vec![]);
    for t in types {
        w.ty(t);
    }
    w.0.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join("")
}

/// Writes public type contract `c` (`&type_exports::TypeExport`) to
/// `w` (`&mut Writer`), including its name, type, interface flag, and methods.
/// Returns `Ok(())`.
///
/// # Errors
///
/// Rejects invalid names, count overflow, and excessive binary size. May
/// partially extend the writer before failure.
fn write_type_contract(w: &mut Writer, c: &type_exports::TypeExport) -> Result<()> {
    w.name(&c.name)?;
    write_symbol_version(w, c.version);
    w.byte(c.default as u8);
    w.ty(&c.ty);
    w.byte(c.interface as u8);
    w.count(c.methods.len())?;
    for (name, sig) in &c.methods {
        w.name(name)?;
        w.sig(sig)?;
    }
    Ok(())
}

/// Reads a type contract from `r` (`&mut Reader<'_>`), returning
/// `type_exports::TypeExport` with its type, interface flag, and methods.
///
/// # Errors
///
/// Rejects invalid fields, complexity or count limits, and truncated input.
/// May advance the cursor before failure; semantic contract checks follow.
fn read_type_contract(r: &mut Reader<'_>) -> Result<type_exports::TypeExport> {
    let name = r.name()?;
    let version = read_symbol_version(r)?;
    let default = r.boolean()?;
    let tag = r.byte()?;
    let ty = r.ty_tag(tag)?;
    let interface = r.boolean()?;
    let mut methods = vec![];
    for _ in 0..r.count(FORMAT_COUNT)? {
        methods.push((r.name()?, r.sig()?));
    }
    Ok(type_exports::TypeExport {
        name,
        version,
        default,
        ty,
        interface,
        methods,
    })
}

/// Snapshot data is separate from application bytecode. The trusted host must
/// bind it to the correct app, user and revision; this format is not encrypted.
///
/// Encodes persistent values from `state` (`&[Value]`) against the schema
/// in `module` (`&Module`). Returns the NXPS snapshot as `Vec<u8>`.
/// Only states marked `Persist` are serialized.
///
/// # Errors
///
/// Rejects inconsistent state shape, invalid values, type mismatches, and
/// snapshot structural-limit violations.
#[cfg(feature = "runtime")]
pub(crate) fn encode_persistent(module: &Module, state: &[Value]) -> Result<Vec<u8>> {
    if state.len() != module.states.len() {
        return Err("state shape mismatch".into());
    }
    let mut w = Writer::message(b"NXPS\x01\0".to_vec());
    w.count(
        module
            .states
            .iter()
            .filter(|s| s.storage == Storage::Persist)
            .count(),
    )?;
    for (s, v) in module.states.iter().zip(state) {
        if s.storage == Storage::Persist {
            v.validate_literal()?;
            if v.ty().contains_reference() {
                return Err("execution references cannot be persisted".into());
            }
            if s.initial.ty() != v.ty() {
                return Err("persistent state type mismatch".into());
            }
            w.name(&s.name)?;
            w.val(v)?;
        }
    }
    Ok(w.0)
}

/// Decodes `bytes` (`&[u8]`) against the persistent schema of `module` (`&Module`).
/// Returns `Vec<(usize, Value)>` containing module-state indices and values;
/// does not mutate application state.
///
/// # Errors
///
/// Rejects invalid headers, structural limits, schema count or type mismatches,
/// unknown or duplicate fields, malformed values, and trailing data.
#[cfg(feature = "runtime")]
pub(crate) fn decode_persistent(
    module: &Module,
    bytes: &[u8],
    storage_budget: usize,
) -> Result<Vec<(usize, Value)>> {
    // Snapshots from before variable counts have version 0.
    let mut r = match bytes.get(..6) {
        Some(b"NXPS\x01\0") => Reader::raw(bytes),
        Some(b"NXPS\0\0") => Reader::descriptor(bytes),
        _ => return Err("invalid persistent snapshot header".into()),
    };
    r.expanded = storage_budget;
    r.take(6)?;
    let expected: std::collections::BTreeMap<_, _> = module
        .states
        .iter()
        .enumerate()
        .filter(|(_, s)| s.storage == Storage::Persist)
        .map(|(i, s)| (s.name.as_str(), (i, s.initial.ty())))
        .collect();
    if r.count(FORMAT_COUNT)? != expected.len() {
        return Err("persistent schema count mismatch".into());
    }
    // Validate the entire snapshot before returning any state updates.
    let mut seen = std::collections::BTreeSet::new();
    let mut result = Vec::new();
    for _ in 0..expected.len() {
        let name = r.name()?;
        let (i, t) = expected
            .get(name.as_str())
            .ok_or("unknown persistent field")?;
        if !seen.insert(*i) {
            return Err("duplicate persistent field".into());
        }
        let ty = r.ty()?;
        if &ty != t {
            return Err("persistent field type mismatch".into());
        }
        let value = r.value_body(&ty)?;
        value.validate()?;
        result.push((*i, value));
    }
    if r.pos != bytes.len() {
        return Err("trailing persistent snapshot data".into());
    }
    Ok(result)
}

#[cfg(test)]
mod execution_opcode_tests {
    use super::*;

    #[test]
    fn execution_instruction_wire_tags_and_operands() {
        let id = Id::new(0x102030405060708090a0b0c0d0e0f001).unwrap();
        let index = 0x1234u64;
        let cases = [
            (56u8, Op::ContextCreate(id), id.bytes().to_vec()),
            (57u8, Op::ContextLoad(index), vec![0x22, 0x34, 0x12]),
            (58u8, Op::ContextStore(index), vec![0x22, 0x34, 0x12]),
            (59u8, Op::RefEqual, vec![]),
            (60u8, Op::FunctionRef(id), id.bytes().to_vec()),
            (61u8, Op::FunctionRefImport(id), id.bytes().to_vec()),
            (62u8, Op::ContextFunctionRef(id), id.bytes().to_vec()),
            (63u8, Op::CallIndirect, vec![]),
            (64u8, Op::AwaitIndirect, vec![]),
            (65u8, Op::CallContext(id), id.bytes().to_vec()),
            (66u8, Op::AwaitContext(id), id.bytes().to_vec()),
            (67u8, Op::VStackCreate(id), id.bytes().to_vec()),
            (68u8, Op::VStackSetBudget, vec![]),
            (69u8, Op::VStackStart, vec![]),
            (70u8, Op::VStackStatus, vec![]),
            (71u8, Op::VStackCancel, vec![]),
            (72u8, Op::VStackYield, vec![]),
            (73u8, Op::VStackSuspend, vec![]),
            (74u8, Op::VStackResume, vec![]),
            (75u8, Op::VStackJoin, vec![]),
            (76u8, Op::VStackFunctionRef(id), id.bytes().to_vec()),
        ];
        for (tag, op, immediate) in cases {
            let mut expected = vec![tag];
            expected.extend(immediate);
            let mut writer = Writer::message(Vec::new());
            writer.op(op.clone()).unwrap();
            assert_eq!(writer.0, expected);
            let mut reader = Reader::raw(&expected);
            assert_eq!(reader.op().unwrap(), op);
            assert_eq!(reader.pos, expected.len());
            for end in 0..expected.len() {
                let mut reader = Reader::raw(&expected[..end]);
                assert!(reader.op().is_err(), "truncated opcode {tag} at {end}");
            }
        }
        for invalid in [45u8, 52, 85, 255] {
            let bytes = [invalid];
            let mut reader = Reader::raw(&bytes);
            assert!(reader.op().is_err());
        }
        for tag in [56u8, 60, 61, 62, 65, 66, 67, 76] {
            let mut bytes = [0u8; 17];
            bytes[0] = tag;
            let mut reader = Reader::raw(&bytes);
            assert!(reader.op().is_err(), "zero ID in opcode {tag}");
        }
    }
}

#[cfg(test)]
mod system_opcode_tests {
    use super::*;

    #[test]
    fn exact_tags_and_system_operand_layout() {
        let id = Id::new(123).unwrap();
        let handler = Id::new(456).unwrap();
        let symbol = NsiSymbol {
            manufacturer: id,
            namespace: handler,
            name: "Connect".into(),
            version: SymbolVersion { major: 2, minor: 3 },
        };
        let signature = Signature {
            args: vec![Type::Int],
            result: Some(Type::Bool),
        };
        let sync = NsiFunction {
            symbol: symbol.clone(),
            signature,
            asynchronous: false,
        };
        let asynchronous = NsiFunction {
            asynchronous: true,
            ..sync.clone()
        };
        let nsi_event = NsiEvent {
            symbol: symbol.clone(),
            args: vec![Type::Int],
        };
        let host_event = HostEvent {
            id,
            alias: "demo".into(),
            name: "Ready".into(),
            args: vec![Type::Int],
        };
        let mut sym = id.bytes().to_vec();
        sym.extend(handler.bytes());
        sym.extend([0x0b, 7]);
        sym.extend(b"Connect");
        sym.extend(2u64.to_le_bytes());
        sym.extend(3u64.to_le_bytes());
        let mut host_bytes = id.bytes().to_vec();
        host_bytes.extend([0x0b, 4]);
        host_bytes.extend(b"demo");
        host_bytes.extend([0x0b, 5]);
        host_bytes.extend(b"Ready");
        host_bytes.extend([0x0b, 1, 1]);
        host_bytes.extend(handler.bytes());
        let mut call_bytes = sym.clone();
        call_bytes.extend([0, 0x0b, 1, 1, 2]);
        let mut await_bytes = sym.clone();
        await_bytes.extend([1, 0x0b, 1, 1, 2]);
        let mut event_bytes = sym;
        event_bytes.extend([0x0b, 1, 1]);
        event_bytes.extend(handler.bytes());
        let cases = [
            (77, Op::SubscribeHost(host_event, handler), host_bytes),
            (78, Op::UnsubscribeHost, vec![]),
            (79, Op::CallNSI(sync), call_bytes),
            (80, Op::AwaitNSI(asynchronous), await_bytes),
            (81, Op::SubscribeNSI(nsi_event, handler), event_bytes),
            (82, Op::UnsubscribeNSI, vec![]),
            (83, Op::Feature(0, vec![0, 1]), vec![0, 0, 0x0b, 2, 0, 1]),
            (
                83,
                Op::Feature(0xabcd, vec![9, 8, 7]),
                vec![0xcd, 0xab, 0x0b, 3, 9, 8, 7],
            ),
            (
                84,
                Op::RestrictOpcode(RestrictionTarget::Opcode(79), RestrictionMode::Trap),
                vec![0, 79, 1],
            ),
            (
                84,
                Op::RestrictOpcode(RestrictionTarget::Feature(0x100), RestrictionMode::Skip),
                vec![1, 0, 1, 0],
            ),
            (85, Op::Info(info::InfoQuery::VMVersion), vec![1]),
            (85, Op::Info(info::InfoQuery::OpcodeRestriction), vec![27]),
            (86, Op::HasChunk, vec![]),
            (87, Op::ReadChunk, vec![]),
            (88, Op::JitMark, vec![]),
            (89, Op::JitEnd, vec![]),
            (90, Op::TakeLocal(0x1234), vec![0x22, 0x34, 0x12]),
            (91, Op::TakeIndex, vec![]),
        ];
        for (tag, op, immediate) in cases {
            assert_eq!(opcode_tag(&op), tag);
            let mut expected = vec![tag];
            expected.extend(immediate);
            let mut writer = Writer::message(Vec::new());
            writer.op(op.clone()).unwrap();
            assert_eq!(writer.0, expected);
            let mut reader = Reader::raw(&expected);
            assert_eq!(reader.op().unwrap(), op);
            assert_eq!(reader.pos, expected.len());
            for end in 0..expected.len() {
                let mut reader = Reader::raw(&expected[..end]);
                assert!(reader.op().is_err());
            }
        }
        assert_eq!((0..=u8::MAX).filter(|tag| is_opcode_tag(*tag)).count(), 90);
        for query in info::QUERIES {
            let mut writer = Writer::message(Vec::new());
            writer.op(Op::Info(*query)).unwrap();
            assert_eq!(writer.0, vec![info::OPCODE, *query as u8]);
            let mut reader = Reader::raw(&writer.0);
            assert_eq!(reader.op().unwrap(), Op::Info(*query));
        }
        for bytes in [
            &[84, 0, 45, 0][..],
            &[84, 0, 52, 1],
            &[84, 2, 0, 0],
            &[84, 0, 79, 2],
            &[85, 0],
            &[85, 255],
        ] {
            let mut reader = Reader::raw(bytes);
            assert!(reader.op().is_err());
        }
    }
}

#[cfg(test)]
mod execution_reference_tests {
    use super::*;

    #[test]
    fn record_wire_decoding_charges_inline_storage_before_allocation() {
        let ty = Type::Struct(
            "Record".into(),
            vec![(
                "data".into(),
                Type::Optional(Arc::new(Type::Array(128, Arc::new(Type::Int)))),
            )]
            .into(),
        );
        let size = crate::native_abi::RecordStorage::allocation_size(&ty).unwrap();
        let mut reader = Reader::raw(&[0x0b, 1, 0]); // one field, absent optional
        reader.expanded = size - 1;
        assert!(reader.value_body(&ty).is_err());
        let mut reader = Reader::raw(&[0x0b, 1, 0]);
        reader.expanded = size;
        assert_eq!(
            reader.value_body(&ty).unwrap(),
            Value::try_zero(ty).unwrap()
        );
    }

    #[test]
    fn execution_reference_wire_tags_and_nulls() {
        let local = DescriptorRef {
            module: None,
            name: "Counter".into(),
            version: SymbolVersion::INITIAL,
        };
        let mut context_bytes = vec![13, 0, 0x0b, 7];
        context_bytes.extend(b"Counter");
        context_bytes.extend(1u64.to_le_bytes());
        context_bytes.extend(0u64.to_le_bytes());
        let external = DescriptorRef {
            module: Some("demo/lib".into()),
            name: "Worker".into(),
            version: SymbolVersion { major: 2, minor: 3 },
        };
        let mut stack_bytes = vec![14, 1, 0x0b, 8];
        stack_bytes.extend(b"demo/lib");
        stack_bytes.extend([0x0b, 6]);
        stack_bytes.extend(b"Worker");
        stack_bytes.extend(2u64.to_le_bytes());
        stack_bytes.extend(3u64.to_le_bytes());
        let callable = Type::Reference(ReferenceType::Callable {
            asynchronous: true,
            signature: Arc::new(Signature {
                args: vec![Type::Int, Type::Bool],
                result: Some(Type::String),
            }),
        });
        let cases = [
            (
                Type::Reference(ReferenceType::Context(local)),
                context_bytes,
            ),
            (
                Type::Reference(ReferenceType::VStack(external)),
                stack_bytes,
            ),
            (callable, vec![15, 1, 0x0b, 2, 1, 2, 3]),
            (Type::Reference(ReferenceType::HostSubscription), vec![16]),
            (Type::Reference(ReferenceType::NsiSubscription), vec![17]),
            (
                Type::Reference(ReferenceType::Callable {
                    asynchronous: false,
                    signature: Arc::new(Signature {
                        args: vec![],
                        result: None,
                    }),
                }),
                vec![15, 0, 0x0b, 0, 0],
            ),
        ];
        for (ty, mut expected) in cases {
            ty.validate().unwrap();
            let value = Value::zero(ty.clone());
            value.validate().unwrap();
            expected.push(0);
            let mut writer = Writer::message(Vec::new());
            writer.val(&value).unwrap();
            assert_eq!(writer.0, expected);
            let mut reader = Reader::raw(&expected);
            assert_eq!(reader.val().unwrap(), value);
            assert_eq!(reader.pos, expected.len());
            for n in 0..expected.len() {
                let mut reader = Reader::raw(&expected[..n]);
                assert!(reader.val().is_err());
            }
            // Host input cannot manufacture a reference, even a typed null.
            assert!(read_values(&expected).is_err());
            *expected.last_mut().unwrap() = 1;
            let mut reader = Reader::raw(&expected);
            assert!(reader.val().is_err());
        }
    }

    #[test]
    fn struct_instance_type_codec_is_reserved_but_guest_use_is_rejected() {
        let owner = Type::Struct(
            "Connection".into(),
            vec![("value".into(), Type::Int)].into(),
        );
        let ty = Type::Reference(ReferenceType::StructInstance(Arc::new(owner)));
        let mut writer = Writer::message(Vec::new());
        writer.ty(&ty);
        assert_eq!(writer.0[0], 18);
        let mut reader = Reader::raw(&writer.0);
        assert_eq!(reader.ty().unwrap(), ty);
        assert_eq!(reader.pos, writer.0.len());
        for n in 0..writer.0.len() {
            let mut reader = Reader::raw(&writer.0[..n]);
            assert!(reader.ty().is_err());
        }
        assert!(ExecutionDescriptors::default().verify_type(&ty).is_err());
        let malformed = [18, 1];
        let mut reader = Reader::raw(&malformed);
        assert!(reader.ty().is_err());
    }

    #[test]
    fn nested_callable_and_reference_types() {
        let inner = Type::Reference(ReferenceType::Callable {
            asynchronous: false,
            signature: Arc::new(Signature {
                args: vec![],
                result: Some(Type::Int),
            }),
        });
        let outer = Type::Reference(ReferenceType::Callable {
            asynchronous: true,
            signature: Arc::new(Signature {
                args: vec![inner.clone()],
                result: Some(inner),
            }),
        });
        let ty = Type::Tuple(vec![Type::Int, Type::Optional(Arc::new(outer))].into());
        let value = Value::zero(ty);
        let mut writer = Writer::message(Vec::new());
        writer.val(&value).unwrap();
        let mut reader = Reader::raw(&writer.0);
        assert_eq!(reader.val().unwrap(), value);
        assert!(read_values(&writer.0).is_err());
        for bytes in [&[13, 2][..], &[14, 2][..], &[15, 2][..]] {
            let mut reader = Reader::raw(bytes);
            assert!(reader.ty().is_err());
        }
    }
}

#[cfg(test)]
mod module_table_tests {
    use super::*;

    #[test]
    fn generic_type_contract_keeps_template_metadata() {
        let ty = crate::type_exports::template(
            "Boxed".into(),
            vec![("T".into(), "any".into())],
            vec![("value".into(), Type::Struct("T".into(), vec![].into()))],
        );
        let mut writer = Writer::module(Vec::new());
        writer.ty(&ty);
        let table_wire = writer.1.take().unwrap().encode();
        let tables = Arc::new(tables::decode(&table_wire).unwrap());
        let mut r = Reader {
            variable_counts: true,
            bytes: &writer.0,
            pos: 0,
            nodes: writer.0.len(),
            tables: Some(tables.clone()),
            expanded: MAX_TABLE_EXPANSION,
        };
        let tag = r.byte().unwrap();
        assert_eq!(r.ty_tag(tag).unwrap(), ty);
        let mut r = Reader {
            variable_counts: true,
            bytes: &writer.0,
            pos: 0,
            nodes: writer.0.len(),
            tables: Some(tables),
            expanded: MAX_TABLE_EXPANSION,
        };
        assert!(r.ty().is_err()); // generic metadata is not a concrete type
    }

    #[test]
    fn indexed_calls_types_and_signatures_roundtrip() {
        let id = Id::symbol("function", "Work");
        let ty = Type::Struct("Record".into(), vec![("number".into(), Type::Int)].into());
        let signature = Signature {
            args: vec![ty.clone()],
            result: Some(ty.clone()),
        };
        let mut writer = Writer::module(Vec::new());
        for _ in 0..2 {
            writer.op(Op::Call(id)).unwrap();
        }
        for _ in 0..2 {
            writer.ty(&ty);
        }
        for _ in 0..2 {
            writer.sig(&signature).unwrap();
        }
        assert_eq!(&writer.0[..6], &[17, 0x0b, 0, 17, 0x0b, 0]);
        assert_eq!(
            &writer.0[6..12],
            &[TYPE_TABLE_REF, 0x0b, 0, TYPE_TABLE_REF, 0x0b, 0]
        );
        assert_eq!(&writer.0[12..], &[0x0b, 0, 0x0b, 0]);
        let table_wire = writer.1.take().unwrap().encode();
        let tables = Arc::new(tables::decode(&table_wire).unwrap());
        assert_eq!(tables.symbols, vec![id]);
        assert_eq!(tables.types.len(), 1);
        assert_eq!(tables.signatures.len(), 1);
        let mut r = Reader {
            variable_counts: true,
            bytes: &writer.0,
            pos: 0,
            nodes: writer.0.len(),
            tables: Some(tables.clone()),
            expanded: MAX_TABLE_EXPANSION,
        };
        for _ in 0..2 {
            assert_eq!(r.op().unwrap(), Op::Call(id));
        }
        for _ in 0..2 {
            assert_eq!(r.ty().unwrap(), ty);
        }
        for _ in 0..2 {
            assert_eq!(r.sig().unwrap(), signature);
        }
        assert_eq!(r.pos, writer.0.len());
        let mut r = Reader {
            variable_counts: true,
            bytes: &[17, 0x0b, 1],
            pos: 0,
            nodes: 3,
            tables: Some(tables.clone()),
            expanded: MAX_TABLE_EXPANSION,
        };
        assert!(r.op().is_err());
        let mut r = Reader {
            variable_counts: true,
            bytes: &[TYPE_TABLE_REF, 0x0b, 1],
            pos: 0,
            nodes: 3,
            tables: Some(tables.clone()),
            expanded: MAX_TABLE_EXPANSION,
        };
        assert!(r.ty().is_err());
        let mut r = Reader {
            variable_counts: true,
            bytes: &[0x0b, 1],
            pos: 0,
            nodes: 2,
            tables: Some(tables.clone()),
            expanded: MAX_TABLE_EXPANSION,
        };
        assert!(r.sig().is_err());
        let mut r = Reader {
            variable_counts: true,
            bytes: &[TYPE_TABLE_REF, 0x0b, 0],
            pos: 0,
            nodes: 3,
            tables: Some(tables),
            expanded: 0,
        };
        assert!(r.ty().is_err());
    }
}

#[cfg(test)]
mod typed_opcode_tests {
    use super::*;

    #[test]
    fn typed_primitive_opcode_wire() {
        let cases = [
            (5, Op::Add(Type::Int), 1),
            (6, Op::Sub(Type::Byte), 11),
            (7, Op::Mul(Type::Float(FloatWidth::F32)), 22),
            (8, Op::Div(Type::Float64), 12),
            (9, Op::Rem(Type::Float(FloatWidth::F512)), 25),
            (10, Op::Neg(Type::Int), 1),
            (11, Op::Eq(Type::Bool), 2),
            (12, Op::Lt(Type::Float(FloatWidth::F8)), 20),
            (13, Op::Le(Type::Float(FloatWidth::F128)), 23),
        ];
        for (tag, op, ty) in cases {
            let mut writer = Writer::module(Vec::new());
            writer.op(op.clone()).unwrap();
            assert_eq!(opcode_tag(&op), tag);
            assert_eq!(writer.0, vec![tag, ty]);
            let mut r = Reader::raw(&writer.0);
            assert_eq!(r.op().unwrap(), op);
            assert_eq!(r.pos, writer.0.len());
            for raw in [[tag].as_slice(), [tag, 0].as_slice(), [tag, 255].as_slice()] {
                assert!(Reader::raw(raw).op().is_err());
            }
        }
    }

    #[test]
    fn typed_complex_opcode_uses_existing_table() {
        let ty = Type::Struct("Pair".into(), vec![("value".into(), Type::Int)].into());
        let op = Op::Eq(ty.clone());
        let mut writer = Writer::module(Vec::new());
        writer.ty(&ty);
        writer.op(op.clone()).unwrap();
        writer.op(op.clone()).unwrap();
        assert_eq!(
            writer.0,
            vec![
                TYPE_TABLE_REF,
                0x0b,
                0,
                11,
                TYPE_TABLE_REF,
                0x0b,
                0,
                11,
                TYPE_TABLE_REF,
                0x0b,
                0
            ]
        );
        let table_wire = writer.1.take().unwrap().encode();
        let tables = Arc::new(tables::decode(&table_wire).unwrap());
        assert_eq!(tables.types.len(), 1);
        let mut r = Reader {
            variable_counts: true,
            bytes: &writer.0,
            pos: 0,
            nodes: writer.0.len(),
            tables: Some(tables.clone()),
            expanded: MAX_TABLE_EXPANSION,
        };
        assert_eq!(r.ty().unwrap(), ty);
        assert_eq!(r.op().unwrap(), op);
        assert_eq!(r.op().unwrap(), op);
        assert_eq!(r.pos, writer.0.len());
        for bytes in [
            &[11, TYPE_TABLE_REF, 0x0b, 1][..],
            &[11, TYPE_TABLE_REF, 0x0b][..],
            &[11, 8][..],
        ] {
            let mut r = Reader {
                variable_counts: true,
                bytes,
                pos: 0,
                nodes: bytes.len(),
                tables: Some(tables.clone()),
                expanded: MAX_TABLE_EXPANSION,
            };
            assert!(r.op().is_err());
        }
    }
}
