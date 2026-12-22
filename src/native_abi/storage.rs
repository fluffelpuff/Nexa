//! Actual aligned ABI storage. No host addresses or mutable raw bytes escape.
//! Dynamic slots are local opaque indices into owned, typed values.
use super::{call_layout, layout_of, type_layout, Shape};
use crate::{EnumBase, Result, Signature, Type, Value};
use std::sync::Arc;

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Word(u64);

#[derive(PartialEq, Eq)]
pub struct Storage {
    ty: Type,
    area: Area,
}

#[derive(Debug, PartialEq, Eq)]
struct Area {
    size: usize,
    // Use aligned words, but preserve little-endian bytes on any host.
    words: Vec<Word>,
    handles: Vec<Value>,
    // Logical cost of inline nodes, excluding the separately traced handles.
    inline_cost: usize,
}

impl Area {
    fn word_count(size: usize) -> usize {
        size / 8 + if size % 8 != 0 { 1 } else { 0 }
    }

    fn allocation_size(size: usize) -> Result<usize> {
        Self::word_count(size)
            .checked_mul(8)
            .ok_or_else(|| "native storage size overflow".into())
    }

    fn new(size: usize, remaining: &mut usize) -> Result<Self> {
        let count = Self::word_count(size);
        let bytes = Self::allocation_size(size)?;
        Self::charge(remaining, bytes)?;
        let mut words = Vec::new();
        words
            .try_reserve_exact(count)
            .map_err(|_| "native storage allocation failed")?;
        words.resize(count, Word(0));
        Ok(Self {
            size,
            words,
            handles: Vec::new(),
            inline_cost: 0,
        })
    }

    fn charge(remaining: &mut usize, bytes: usize) -> Result<()> {
        *remaining = remaining
            .checked_sub(bytes)
            .ok_or("record storage budget exceeded")?;
        Ok(())
    }

    fn write_fields(
        &mut self,
        fields: &[super::FieldLayout],
        items: &[Value],
        remaining: &mut usize,
    ) -> Result<()> {
        let mut pending = Vec::new();
        for (field, item) in fields.iter().zip(items).rev() {
            pending.push((item, field.offset));
        }
        while let Some((value, offset)) = pending.pop() {
            match value {
                Value::Record(ty, storage) => {
                    self.copy_record(&storage.area, ty, offset, remaining)?;
                    continue;
                }
                Value::String(_)
                | Value::Error(_)
                | Value::Sequence(Type::Slice(_), _)
                | Value::Map(..)
                | Value::LiveReference(_) => {
                    self.write_handle(offset, value, remaining)?;
                    continue;
                }
                _ => self.inline_cost = self.inline_cost.saturating_add(64),
            }
            match value {
                Value::Int(n) => self.write(offset, &n.to_le_bytes())?,
                Value::Float64(n) => self.write(offset, &n.to_le_bytes())?,
                Value::Float(_, bytes) => {
                    self.inline_cost = self.inline_cost.saturating_add(bytes.len());
                    self.write(offset, bytes)?;
                }
                Value::Byte(n) => self.write(offset, &[*n])?,
                Value::Bool(n) => self.write(offset, &[u8::from(*n)])?,
                Value::Enum(Type::Enum(_, EnumBase::Int, _), n) => {
                    self.write(offset, &n.to_le_bytes())?
                }
                Value::Enum(Type::Enum(_, EnumBase::Byte, _), n) => {
                    self.write(offset, &[u8::try_from(*n).map_err(|_| "native enum byte")?])?
                }
                Value::Tuple(ty, items) => {
                    let Shape::Fields(fields) = layout_of(ty)?.shape else {
                        return Err("invalid native field layout".into());
                    };
                    for (field, item) in fields.iter().zip(items.iter()).rev() {
                        pending.push((item, crate::limits::add_size(offset, field.offset)?));
                    }
                }
                Value::Sequence(ty @ Type::Array(..), items) => {
                    let Shape::Array { stride, .. } = layout_of(ty)?.shape else {
                        return Err("invalid native array layout".into());
                    };
                    for (i, item) in items.iter().enumerate().rev() {
                        pending.push((
                            item,
                            crate::limits::add_size(
                                offset,
                                i.checked_mul(stride)
                                    .ok_or("native array offset overflow")?,
                            )?,
                        ));
                    }
                }
                Value::Optional(ty, item) => {
                    if let Some(item) = item {
                        let Shape::Optional { payload } = layout_of(ty)?.shape else {
                            return Err("invalid native optional layout".into());
                        };
                        self.write(offset, &[1])?;
                        pending.push((
                            item.as_ref(),
                            crate::limits::add_size(offset, payload.offset)?,
                        ));
                    }
                }
                Value::NullReference(_) => self.write(offset, &[0; 8])?,
                _ => return Err("invalid native storage value".into()),
            }
        }
        Ok(())
    }

    /**
     * Places the whole inline region of `source` at `to`. A region without
     * handle slots has nothing to renumber, so its bytes and logical cost are
     * taken over without walking its members.
     */
    fn copy_record(
        &mut self,
        source: &Self,
        ty: &Type,
        to: usize,
        remaining: &mut usize,
    ) -> Result<()> {
        if !source.handles.is_empty() {
            return self.copy_inline(source, ty, 0, to, remaining, None);
        }
        let mut chunk = [0; 64];
        for from in (0..source.size).step_by(chunk.len()) {
            let bytes = &mut chunk[..(source.size - from).min(64)];
            source.read_into(from, bytes)?;
            self.write(crate::limits::add_size(to, from)?, bytes)?;
        }
        self.inline_cost = self.inline_cost.saturating_add(source.inline_cost);
        Ok(())
    }

    fn write_handle(&mut self, offset: usize, value: &Value, remaining: &mut usize) -> Result<()> {
        let index = u64::try_from(self.handles.len())
            .map_err(|_| "native handle index overflow")?
            .checked_add(1)
            .ok_or("native handle index overflow")?;
        // Same per-value slot charge as the VM retained-memory walk.
        Self::charge(remaining, 64)?;
        self.handles
            .try_reserve(1)
            .map_err(|_| "native handle allocation failed")?;
        self.handles.push(value.clone());
        self.write(offset, &index.to_le_bytes())
    }

    fn handle(&self, token: u64, ty: &Type) -> Result<&Value> {
        let index = usize::try_from(token.checked_sub(1).ok_or("invalid native handle")?)
            .map_err(|_| "native handle index overflow")?;
        let value = self.handles.get(index).ok_or("invalid native handle")?;
        if &value.ty() != ty {
            return Err("native handle type mismatch".into());
        }
        Ok(value)
    }

    // Transfer a typed inline region between independent record allocations.
    // Only its own live handle slots are copied; indices are relative to the
    // destination. Padding remains zero. The traversal never uses host pointers.
    fn copy_inline(
        &mut self,
        source: &Self,
        ty: &Type,
        from: usize,
        to: usize,
        remaining: &mut usize,
        replacement: Option<(usize, &Value)>,
    ) -> Result<()> {
        let mut pending = vec![(ty, from, to)];
        while let Some((ty, from, to)) = pending.pop() {
            let layout = layout_of(ty)?;
            if layout.shape == Shape::Handle {
                if let Some((_, value)) = replacement.filter(|(offset, _)| *offset == from) {
                    if matches!(value, Value::NullReference(_)) {
                        self.inline_cost = self.inline_cost.saturating_add(64);
                        self.write(to, &[0; 8])?;
                    } else {
                        self.write_handle(to, value, remaining)?;
                    }
                    continue;
                }
                let token = u64::from_le_bytes(source.read(from)?);
                if token == 0 && matches!(ty, Type::Reference(_)) {
                    self.inline_cost = self.inline_cost.saturating_add(64);
                    self.write(to, &[0; 8])?;
                } else {
                    self.write_handle(to, source.handle(token, ty)?, remaining)?;
                }
                continue;
            }
            self.inline_cost = self.inline_cost.saturating_add(64);
            let offsets = |offset| -> Result<(usize, usize)> {
                Ok((
                    crate::limits::add_size(from, offset)?,
                    crate::limits::add_size(to, offset)?,
                ))
            };
            match layout.shape {
                Shape::Scalar => {
                    if matches!(ty, Type::Float(_)) {
                        self.inline_cost = self.inline_cost.saturating_add(layout.layout.size);
                    }
                    let mut raw = [0; 64];
                    let bytes = raw
                        .get_mut(..layout.layout.size)
                        .ok_or("native scalar size")?;
                    source.read_into(from, bytes)?;
                    self.write(to, bytes)?;
                }
                Shape::Fields(fields) => {
                    let types: Vec<&Type> = match ty {
                        Type::Tuple(types) => types.iter().collect(),
                        Type::Struct(_, members) => members.iter().map(|(_, ty)| ty).collect(),
                        _ => return Err("invalid native field layout".into()),
                    };
                    for (field, child) in fields.iter().zip(types).rev() {
                        let (from, to) = offsets(field.offset)?;
                        pending.push((child, from, to));
                    }
                }
                Shape::Array { count, stride, .. } => {
                    let Type::Array(_, element) = ty else {
                        return Err("invalid native array layout".into());
                    };
                    for i in (0..count).rev() {
                        let (from, to) = offsets(
                            i.checked_mul(stride)
                                .ok_or("native array offset overflow")?,
                        )?;
                        pending.push((element.as_ref(), from, to));
                    }
                }
                Shape::Optional { payload } => {
                    let Type::Optional(element) = ty else {
                        return Err("invalid native optional layout".into());
                    };
                    let tag = source.read::<1>(from)?[0];
                    match tag {
                        0 => {}
                        1 => {
                            self.write(to, &[1])?;
                            let (from, to) = offsets(payload.offset)?;
                            pending.push((element.as_ref(), from, to));
                        }
                        _ => return Err("invalid native optional tag".into()),
                    }
                }
                Shape::Handle => unreachable!(),
            }
        }
        Ok(())
    }

    fn write(&mut self, offset: usize, bytes: &[u8]) -> Result<()> {
        if crate::limits::add_size(offset, bytes.len())? > self.size {
            return Err("native storage bounds".into());
        }
        for (i, byte) in bytes.iter().enumerate() {
            let pos = offset + i;
            let word = &mut self.words[pos / 8];
            let mut raw = word.0.to_ne_bytes();
            raw[pos % 8] = *byte;
            word.0 = u64::from_ne_bytes(raw);
        }
        Ok(())
    }

    fn read_into(&self, offset: usize, bytes: &mut [u8]) -> Result<()> {
        if crate::limits::add_size(offset, bytes.len())? > self.size {
            return Err("native storage bounds".into());
        }
        for (i, byte) in bytes.iter_mut().enumerate() {
            let pos = offset + i;
            *byte = self.words[pos / 8].0.to_ne_bytes()[pos % 8];
        }
        Ok(())
    }

    fn read<const N: usize>(&self, offset: usize) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        self.read_into(offset, &mut bytes)?;
        Ok(bytes)
    }

    // Validate raw CPU output using the shared type layout. Charge the
    // existing logical per-value cost before expanding aggregate worklists,
    // including arrays of zero-sized values. No raw handle is resolved here.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn validate_machine_inline(
        &self,
        ty: &Type,
        offset: usize,
        mut remaining: usize,
    ) -> Result<()> {
        let mut pending = vec![(ty, offset)];
        Self::charge(&mut remaining, 64)?;
        while let Some((ty, offset)) = pending.pop() {
            let layout = type_layout(ty)?;
            let mut reserve = |count: usize| -> Result<()> {
                Self::charge(
                    &mut remaining,
                    count.checked_mul(64).ok_or("native output size overflow")?,
                )?;
                pending
                    .try_reserve(count)
                    .map_err(|_| "native output validation allocation failed".into())
            };
            match layout.shape {
                Shape::Scalar => {
                    if matches!(ty, Type::Float(_)) {
                        Self::charge(&mut remaining, layout.layout.size)?;
                    }
                    self.value_at(ty, offset, &mut remaining)?;
                }
                Shape::Fields(fields) => {
                    reserve(fields.len())?;
                    match ty {
                        Type::Tuple(types) => {
                            for (field, child) in fields.iter().zip(types.iter()) {
                                pending
                                    .push((child, crate::limits::add_size(offset, field.offset)?));
                            }
                        }
                        Type::Struct(_, members) => {
                            for (field, (_, child)) in fields.iter().zip(members.iter()) {
                                pending
                                    .push((child, crate::limits::add_size(offset, field.offset)?));
                            }
                        }
                        _ => return Err("invalid native field layout".into()),
                    }
                }
                Shape::Array { count, stride, .. } => {
                    let Type::Array(_, element) = ty else {
                        return Err("invalid native array layout".into());
                    };
                    reserve(count)?;
                    for i in 0..count {
                        let field = i
                            .checked_mul(stride)
                            .ok_or("native array offset overflow")?;
                        pending.push((element.as_ref(), crate::limits::add_size(offset, field)?));
                    }
                }
                Shape::Optional { payload } => {
                    let Type::Optional(element) = ty else {
                        return Err("invalid native optional layout".into());
                    };
                    match self.read::<1>(offset)?[0] {
                        0 => {}
                        1 => {
                            reserve(1)?;
                            pending.push((
                                element.as_ref(),
                                crate::limits::add_size(offset, payload.offset)?,
                            ));
                        }
                        _ => return Err("invalid native optional tag".into()),
                    }
                }
                Shape::Handle => return Err("invalid native CPU leaf output".into()),
            }
        }
        Ok(())
    }

    // Remove every active handle token from a private, typed staging area.
    // The original values and the handle table stay owned by the VM. Absent
    // optional payloads are already zeroed by the ABI encoder.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn redact_machine_handles(&mut self, ty: &Type, remaining: usize) -> Result<()> {
        self.redact_machine_handles_at(ty, 0, remaining)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn redact_machine_handles_at(
        &mut self,
        ty: &Type,
        offset: usize,
        mut remaining: usize,
    ) -> Result<()> {
        Self::charge(&mut remaining, 64)?;
        let mut pending = vec![(ty, offset)];
        while let Some((ty, offset)) = pending.pop() {
            let layout = type_layout(ty)?;
            let mut reserve = |count: usize| -> Result<()> {
                Self::charge(
                    &mut remaining,
                    count
                        .checked_mul(64)
                        .ok_or("native projection size overflow")?,
                )?;
                pending
                    .try_reserve(count)
                    .map_err(|_| "native projection allocation failed".into())
            };
            match layout.shape {
                Shape::Scalar => {}
                Shape::Handle => self.write(offset, &[0; 8])?,
                Shape::Fields(fields) => {
                    reserve(fields.len())?;
                    match ty {
                        Type::Tuple(types) => {
                            for (field, child) in fields.iter().zip(types.iter()) {
                                pending
                                    .push((child, crate::limits::add_size(offset, field.offset)?));
                            }
                        }
                        Type::Struct(_, members) => {
                            for (field, (_, child)) in fields.iter().zip(members.iter()) {
                                pending
                                    .push((child, crate::limits::add_size(offset, field.offset)?));
                            }
                        }
                        _ => return Err("invalid native field layout".into()),
                    }
                }
                Shape::Array { count, stride, .. } => {
                    let Type::Array(_, element) = ty else {
                        return Err("invalid native array layout".into());
                    };
                    reserve(count)?;
                    for i in 0..count {
                        let field = i
                            .checked_mul(stride)
                            .ok_or("native array offset overflow")?;
                        pending.push((element.as_ref(), crate::limits::add_size(offset, field)?));
                    }
                }
                Shape::Optional { payload } => {
                    let Type::Optional(element) = ty else {
                        return Err("invalid native optional layout".into());
                    };
                    match self.read::<1>(offset)?[0] {
                        0 => {}
                        1 => {
                            reserve(1)?;
                            pending.push((
                                element.as_ref(),
                                crate::limits::add_size(offset, payload.offset)?,
                            ));
                        }
                        _ => return Err("invalid native optional tag".into()),
                    }
                }
            }
        }
        Ok(())
    }

    // Materialize only the requested typed value. Nested records remain
    // storage-backed, with their own handle indices and no retained field list.
    fn value_at(&self, ty: &Type, offset: usize, remaining: &mut usize) -> Result<Value> {
        enum Step<'a> {
            Visit(&'a Type, usize),
            Finish(&'a Type, usize),
        }
        let mut pending = vec![Step::Visit(ty, offset)];
        let mut built = Vec::<Value>::new();
        while let Some(step) = pending.pop() {
            match step {
                Step::Visit(ty, offset) => {
                    let value = match ty {
                        Type::Int => Value::Int(i64::from_le_bytes(self.read(offset)?)),
                        Type::Float64 => Value::Float64(u64::from_le_bytes(self.read(offset)?)),
                        Type::Float(w) => {
                            let mut bytes = vec![0; w.bytes()];
                            self.read_into(offset, &mut bytes)?;
                            Value::Float(*w, bytes.into())
                        }
                        Type::Byte => Value::Byte(self.read::<1>(offset)?[0]),
                        Type::Bool => match self.read::<1>(offset)?[0] {
                            0 => Value::Bool(false),
                            1 => Value::Bool(true),
                            _ => return Err("invalid native bool".into()),
                        },
                        Type::Enum(_, base, _) => Value::Enum(
                            ty.clone(),
                            match base {
                                EnumBase::Int => i64::from_le_bytes(self.read(offset)?),
                                EnumBase::Byte => i64::from(self.read::<1>(offset)?[0]),
                            },
                        ),
                        Type::Struct(..) => {
                            let mut record =
                                Storage::new(ty.clone(), layout_of(ty)?.layout.size, remaining)?;
                            record
                                .area
                                .copy_inline(self, ty, offset, 0, remaining, None)?;
                            Value::Record(ty.clone(), Arc::new(record))
                        }
                        Type::Tuple(types) => {
                            let Shape::Fields(fields) = layout_of(ty)?.shape else {
                                return Err("invalid native field layout".into());
                            };
                            pending.push(Step::Finish(ty, fields.len()));
                            for (field, child) in fields.iter().zip(types.iter()).rev() {
                                pending.push(Step::Visit(
                                    child,
                                    crate::limits::add_size(offset, field.offset)?,
                                ));
                            }
                            continue;
                        }
                        Type::Array(_, element) => {
                            let Shape::Array { count, stride, .. } = layout_of(ty)?.shape else {
                                return Err("invalid native array layout".into());
                            };
                            pending.push(Step::Finish(ty, count));
                            for i in (0..count).rev() {
                                pending.push(Step::Visit(
                                    element.as_ref(),
                                    crate::limits::add_size(
                                        offset,
                                        i.checked_mul(stride)
                                            .ok_or("native array offset overflow")?,
                                    )?,
                                ));
                            }
                            continue;
                        }
                        Type::Optional(element) => match self.read::<1>(offset)?[0] {
                            0 => Value::Optional(ty.clone(), None),
                            1 => {
                                let Shape::Optional { payload } = layout_of(ty)?.shape else {
                                    return Err("invalid native optional layout".into());
                                };
                                pending.push(Step::Finish(ty, 1));
                                pending.push(Step::Visit(
                                    element.as_ref(),
                                    crate::limits::add_size(offset, payload.offset)?,
                                ));
                                continue;
                            }
                            _ => return Err("invalid native optional tag".into()),
                        },
                        Type::Reference(_)
                        | Type::String
                        | Type::Error
                        | Type::Slice(_)
                        | Type::Map(..) => {
                            let token = u64::from_le_bytes(self.read(offset)?);
                            if let (0, Type::Reference(reference)) = (token, ty) {
                                Value::NullReference(reference.clone())
                            } else {
                                self.handle(token, ty)?.clone()
                            }
                        }
                    };
                    built.push(value);
                }
                Step::Finish(ty, count) => {
                    let start = built
                        .len()
                        .checked_sub(count)
                        .ok_or("invalid native storage traversal")?;
                    let items = built.split_off(start);
                    built.push(match ty {
                        Type::Tuple(_) => Value::Tuple(ty.clone(), items.into()),
                        Type::Array(..) => Value::Sequence(ty.clone(), items.into()),
                        Type::Optional(_) => Value::Optional(
                            ty.clone(),
                            Some(Arc::new(
                                items.into_iter().next().ok_or("missing optional value")?,
                            )),
                        ),
                        _ => return Err("invalid native aggregate".into()),
                    });
                }
            }
        }
        if built.len() != 1 {
            return Err("invalid native storage traversal".into());
        }
        let value = built.pop().ok_or("missing native storage value")?;
        value.validate()?;
        Ok(value)
    }
}

// Keep the record's existing diagnostic representation independent of the
// internal sharing of its byte area with native call storage.
impl std::fmt::Debug for Storage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Storage")
            .field("ty", &self.ty)
            .field("size", &self.area.size)
            .field("words", &self.area.words)
            .field("handles", &self.area.handles)
            .field("inline_cost", &self.area.inline_cost)
            .finish()
    }
}

impl Storage {
    pub(crate) fn allocation_size(ty: &Type) -> Result<usize> {
        Area::allocation_size(type_layout(ty)?.layout.size)
    }

    fn new(ty: Type, size: usize, remaining: &mut usize) -> Result<Self> {
        Ok(Self {
            ty,
            area: Area::new(size, remaining)?,
        })
    }

    pub(crate) fn from_fields(ty: &Type, items: &[Value], remaining: &mut usize) -> Result<Self> {
        Value::validate_record_fields(ty, items)?;
        let layout = layout_of(ty)?;
        let Shape::Fields(fields) = layout.shape else {
            return Err("invalid native record layout".into());
        };
        let mut result = Self::new(ty.clone(), layout.layout.size, remaining)?;
        result.area.inline_cost = 64;
        result.area.write_fields(&fields, items, remaining)?;
        Ok(result)
    }

    pub(crate) fn handles(&self) -> &[Value] {
        &self.area.handles
    }
    pub(crate) fn allocated_bytes(&self) -> usize {
        self.area.words.len() * 8
    }

    pub(crate) fn ty(&self) -> &Type {
        &self.ty
    }
    pub(crate) fn inline_cost(&self) -> usize {
        self.area.inline_cost
    }

    /// Read a regular struct field as a typed value, using the shared ABI layout.
    pub fn field(&self, index: usize) -> Result<Value> {
        self.field_with_storage_budget(index, &mut { usize::MAX })
    }

    pub(crate) fn field_with_storage_budget(
        &self,
        index: usize,
        remaining: &mut usize,
    ) -> Result<Value> {
        let Type::Struct(_, members) = &self.ty else {
            return Err("expected struct".into());
        };
        let (_, ty) = members.get(index).ok_or("field index")?;
        let Shape::Fields(fields) = layout_of(&self.ty)?.shape else {
            return Err("invalid native field layout".into());
        };
        self.area.value_at(ty, fields[index].offset, remaining)
    }

    // Resolve a chain of inline struct fields without materializing intermediate
    // records. The path is relative to this storage, not a caller-supplied offset.
    fn native_field_location(&self, path: &[usize]) -> Result<(&Type, usize)> {
        if path.is_empty() {
            return Err("missing native field path".into());
        }
        let mut ty = &self.ty;
        let mut offset = 0;
        for &index in path {
            let Type::Struct(_, members) = ty else {
                return Err("expected native struct field".into());
            };
            let (_, child) = members.get(index).ok_or("native field index")?;
            let Shape::Fields(fields) = type_layout(ty)?.shape else {
                return Err("invalid native field layout".into());
            };
            let field = fields.get(index).ok_or("native field index")?;
            offset = crate::limits::add_size(offset, field.offset)?;
            if crate::limits::add_size(offset, field.layout.size)? > self.area.size {
                return Err("native storage bounds".into());
            }
            ty = child;
        }
        Ok((ty, offset))
    }

    pub(crate) fn native_read_scalar(
        &self,
        path: &[usize],
        remaining: &mut usize,
    ) -> Result<Value> {
        let (ty, offset) = self.native_field_location(path)?;
        let layout = type_layout(ty)?;
        if layout.shape != Shape::Scalar {
            return Err("expected native scalar field".into());
        }
        let mut available = *remaining;
        // Wide scalars use an owned byte payload when returned as a Value.
        if matches!(ty, Type::Float(_)) {
            Area::charge(&mut available, layout.layout.size)?;
        }
        let value = self.area.value_at(ty, offset, &mut available)?;
        *remaining = available;
        Ok(value)
    }

    // Dynamic field tokens stay relative to this very record's handle table.
    pub(crate) fn native_field_handle(&self, path: &[usize]) -> Result<(&Type, u64)> {
        let (ty, offset) = self.native_field_location(path)?;
        if type_layout(ty)?.shape != Shape::Handle {
            return Err("expected native handle field".into());
        }
        Ok((ty, u64::from_le_bytes(self.area.read(offset)?)))
    }

    // Preserve immutable value aliases and the existing arena journal. Copy
    // the ABI area, then write only the selected scalar bytes at their offset.
    // No intermediate record or field list is materialized; handle indices,
    // unrelated fields and padding remain identical.
    pub(crate) fn native_scalar_replacement(
        &self,
        path: &[usize],
        value: &Value,
        remaining: &mut usize,
    ) -> Result<Self> {
        let (ty, offset) = self.native_field_location(path)?;
        if type_layout(ty)?.shape != Shape::Scalar {
            return Err("expected native scalar field".into());
        }
        if &value.ty() != ty {
            return Err("native field type mismatch".into());
        }
        value.validate()?;
        let mut available = *remaining;
        let handles_cost = self
            .area
            .handles
            .len()
            .checked_mul(64)
            .ok_or("native handle size overflow")?;
        Area::charge(&mut available, handles_cost)?;
        let mut area = Area::new(self.area.size, &mut available)?;
        area.words.copy_from_slice(&self.area.words);
        area.handles
            .try_reserve_exact(self.area.handles.len())
            .map_err(|_| "native handle allocation failed")?;
        area.handles.extend(self.area.handles.iter().cloned());
        area.inline_cost = self.area.inline_cost;
        match value {
            Value::Int(n) => area.write(offset, &n.to_le_bytes())?,
            Value::Float64(n) => area.write(offset, &n.to_le_bytes())?,
            Value::Float(_, bytes) => area.write(offset, bytes)?,
            Value::Byte(n) => area.write(offset, &[*n])?,
            Value::Bool(n) => area.write(offset, &[u8::from(*n)])?,
            Value::Enum(Type::Enum(_, EnumBase::Int, _), n) => {
                area.write(offset, &n.to_le_bytes())?
            }
            Value::Enum(Type::Enum(_, EnumBase::Byte, _), n) => {
                area.write(offset, &[u8::try_from(*n).map_err(|_| "native enum byte")?])?
            }
            _ => return Err("expected native scalar field".into()),
        }
        *remaining = available;
        Ok(Self {
            ty: self.ty.clone(),
            area,
        })
    }

    // Build an independent payload for the existing first-write journal.
    // Rebuild local handle indices from live fields, so a removed reference
    // cannot remain as an unreferenced entry in the new payload.
    pub(crate) fn native_handle_replacement(
        &self,
        path: &[usize],
        value: &Value,
        remaining: &mut usize,
    ) -> Result<Self> {
        let (ty, offset) = self.native_field_location(path)?;
        if type_layout(ty)?.shape != Shape::Handle {
            return Err("expected native handle field".into());
        }
        if &value.ty() != ty {
            return Err("native field type mismatch".into());
        }
        value.validate()?;
        let old_token = u64::from_le_bytes(self.area.read(offset)?);
        let old_null = old_token == 0 && matches!(ty, Type::Reference(_));
        if !old_null {
            self.area.handle(old_token, ty)?;
        }
        let new_null = matches!(value, Value::NullReference(_));
        let mut available = *remaining;
        let mut area = Area::new(self.area.size, &mut available)?;
        area.copy_inline(
            &self.area,
            &self.ty,
            0,
            0,
            &mut available,
            Some((offset, value)),
        )?;
        // Preserve the existing logical node charge for every other field.
        area.inline_cost = match (old_null, new_null) {
            (true, false) => self
                .area
                .inline_cost
                .checked_sub(64)
                .ok_or("native inline cost underflow")?,
            (false, true) => self
                .area
                .inline_cost
                .checked_add(64)
                .ok_or("native inline cost overflow")?,
            _ => self.area.inline_cost,
        };
        *remaining = available;
        Ok(Self {
            ty: self.ty.clone(),
            area,
        })
    }

    pub(crate) fn fields(&self) -> Result<Vec<Value>> {
        self.fields_with_storage_budget(&mut { usize::MAX })
    }

    pub(crate) fn fields_with_storage_budget(&self, remaining: &mut usize) -> Result<Vec<Value>> {
        let Type::Struct(_, members) = &self.ty else {
            return Err("expected struct".into());
        };
        let Shape::Fields(fields) = layout_of(&self.ty)?.shape else {
            return Err("invalid native field layout".into());
        };
        members
            .iter()
            .zip(fields)
            .map(|((_, ty), field)| self.area.value_at(ty, field.offset, remaining))
            .collect()
    }
}

/// Separate, aligned call areas owned by the VM for a single native invocation.
/// The result area is initially zeroed, not a validated return value.
/// Dropping the owner releases both areas and their local handle entries.
#[derive(Debug)]
pub(crate) struct CallStorage {
    inputs: Area,
    output: Option<Area>,
    output_written: bool,
    retained: Vec<Value>,
}

impl CallStorage {
    pub(crate) fn new(
        signature: &Signature,
        args: &[Value],
        remaining: &mut usize,
    ) -> Result<Self> {
        let layout = call_layout(signature)?;
        if signature.args.len() != args.len() {
            return Err("native argument count mismatch".into());
        }
        for (ty, value) in signature.args.iter().zip(args) {
            if &value.ty() != ty {
                return Err("native argument type mismatch".into());
            }
            value.validate()?;
        }
        let Shape::Fields(fields) = layout.inputs.shape else {
            return Err("invalid native input layout".into());
        };
        let input_bytes = Area::allocation_size(layout.inputs.layout.size)?;
        let output_bytes = layout
            .output
            .as_ref()
            .map(|area| Area::allocation_size(area.layout.size))
            .transpose()?
            .unwrap_or(0);
        let total = crate::limits::add_size(input_bytes, output_bytes)?;
        // Both fixed areas must fit before allocating either. Handle entries
        // consume the same allowance while encoding the borrowed arguments.
        if total > *remaining {
            return Err("native call storage budget exceeded".into());
        }
        let mut available = *remaining;
        let mut inputs = Area::new(layout.inputs.layout.size, &mut available)?;
        let output = layout
            .output
            .as_ref()
            .map(|area| Area::new(area.layout.size, &mut available))
            .transpose()?;
        inputs.write_fields(&fields, args, &mut available)?;
        *remaining = available;
        Ok(Self {
            inputs,
            output,
            output_written: false,
            retained: Vec::new(),
        })
    }

    pub(crate) fn allocated_bytes(&self) -> usize {
        self.inputs.words.len().saturating_mul(8).saturating_add(
            self.output
                .as_ref()
                .map_or(0, |area| area.words.len().saturating_mul(8)),
        )
    }

    pub(crate) fn roots(&self) -> impl Iterator<Item = &Value> {
        self.inputs
            .handles
            .iter()
            .chain(self.output.iter().flat_map(|area| area.handles.iter()))
            .chain(self.retained.iter())
    }

    pub(crate) fn logical_size(&self) -> usize {
        self.roots().fold(self.allocated_bytes(), |size, value| {
            size.saturating_add(value.logical_size())
        })
    }

    pub(crate) fn retain(&mut self, value: &Value) -> Result<()> {
        self.retained
            .try_reserve(1)
            .map_err(|_| "native root allocation failed")?;
        self.retained.push(value.clone());
        Ok(())
    }

    pub(crate) fn argument(
        &self,
        signature: &Signature,
        index: usize,
        remaining: &mut usize,
    ) -> Result<Value> {
        let ty = signature
            .args
            .get(index)
            .ok_or("invalid native argument index")?;
        let Shape::Fields(fields) = call_layout(signature)?.inputs.shape else {
            return Err("invalid native input layout".into());
        };
        self.inputs.value_at(ty, fields[index].offset, remaining)
    }

    pub(crate) fn input_handle<'a>(
        &self,
        signature: &'a Signature,
        index: usize,
    ) -> Result<(&'a Type, u64)> {
        let ty = signature
            .args
            .get(index)
            .ok_or("invalid native argument index")?;
        if type_layout(ty)?.shape != Shape::Handle {
            return Err("expected native handle argument".into());
        }
        let Shape::Fields(fields) = call_layout(signature)?.inputs.shape else {
            return Err("invalid native input layout".into());
        };
        Ok((
            ty,
            u64::from_le_bytes(self.inputs.read(fields[index].offset)?),
        ))
    }

    // Byte offsets are relative to the live call area, not host addresses.
    // Area::read_into checks the logical size, excluding allocation padding.
    pub(crate) fn read_input_bytes(&self, offset: usize, bytes: &mut [u8]) -> Result<()> {
        self.inputs.read_into(offset, bytes)
    }

    pub(crate) fn read_output_bytes(&self, offset: usize, bytes: &mut [u8]) -> Result<()> {
        if !self.output_written {
            return Err("native output not initialized".into());
        }
        self.output
            .as_ref()
            .ok_or("missing native output area")?
            .read_into(offset, bytes)
    }

    // A fixed array lives inline in the original call area. Resolve a
    // runtime index to a bounded element view before binding a CPU base.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn machine_array_index_offset(
        &self,
        signature: &Signature,
        index: i64,
        view_size: usize,
    ) -> Result<usize> {
        self.checked_machine_array_index_offset(signature, index, view_size, false)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn checked_machine_array_index_offset(
        &self,
        signature: &Signature,
        index: i64,
        view_size: usize,
        masked: bool,
    ) -> Result<usize> {
        let Some(ty @ Type::Array(_, element)) = signature.args.first() else {
            return Err("expected native array argument".into());
        };
        if signature.result.as_ref() != Some(element.as_ref())
            || super::machine_inline_type(element) == masked
        {
            return Err("invalid native array element type".into());
        }
        let Shape::Array {
            count,
            element,
            stride,
        } = type_layout(ty)?.shape
        else {
            return Err("invalid native array layout".into());
        };
        if view_size != element.size {
            return Err("invalid native array element view size".into());
        }
        let index = usize::try_from(index).map_err(|_| "index out of range")?;
        if index >= count {
            return Err("index out of range".into());
        }
        let Shape::Fields(fields) = call_layout(signature)?.inputs.shape else {
            return Err("invalid native input layout".into());
        };
        let field = fields.first().ok_or("missing native array field")?;
        let relative = index
            .checked_mul(stride)
            .ok_or("native array offset overflow")?;
        if relative
            .checked_add(element.size)
            .is_none_or(|end| end > field.layout.size)
        {
            return Err("native array element memory bounds".into());
        }
        let offset = field
            .offset
            .checked_add(relative)
            .ok_or("native array offset overflow")?;
        if offset
            .checked_add(element.size)
            .is_none_or(|end| end > self.inputs.size)
        {
            return Err("native array element memory bounds".into());
        }
        Ok(offset)
    }

    // Only private array staging may use a handle-bearing indexed view.
    // Mask every handle before granting the CPU access to the selected bytes.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn redact_machine_index_transfer(
        &mut self,
        signature: &Signature,
        index: i64,
        remaining: usize,
    ) -> Result<usize> {
        let [ty @ Type::Array(..)] = signature.args.as_slice() else {
            return Err("invalid native indexed transfer signature".into());
        };
        let size = self
            .output
            .as_ref()
            .ok_or("missing native output area")?
            .size;
        if self.output_written {
            return Err("native output already written".into());
        }
        let offset = self.checked_machine_array_index_offset(signature, index, size, true)?;
        self.inputs.redact_machine_handles(ty, remaining)?;
        Ok(offset)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn check_machine_index_transfer(&self, offset: usize) -> Result<()> {
        let output = self.output.as_ref().ok_or("missing native output area")?;
        if self.output_written
            || offset
                .checked_add(output.size)
                .is_none_or(|end| end > self.inputs.size)
        {
            return Err("invalid native indexed transfer bounds".into());
        }
        for i in 0..output.size {
            if self.inputs.read::<1>(offset + i)? != output.read::<1>(i)? {
                return Err("native handle transfer result mismatch".into());
            }
        }
        Ok(())
    }

    // Bind only the selected field of a private record/tuple input area.
    // The existing input address prefix consumes this checked byte offset.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn stage_machine_field_input(
        &mut self,
        signature: &Signature,
        field: u64,
        remaining: usize,
    ) -> Result<usize> {
        let [owner @ (Type::Struct(..) | Type::Tuple(_))] = signature.args.as_slice() else {
            return Err("invalid native field input signature".into());
        };
        let ty = owner.field(field)?;
        if signature.result.as_ref() != Some(&ty) || self.output_written {
            return Err("invalid native field input signature".into());
        }
        let owner_layout = type_layout(owner)?;
        let Shape::Fields(fields) = owner_layout.shape else {
            return Err("invalid native field layout".into());
        };
        let selected = fields
            .get(crate::limits::position(field))
            .ok_or("field index")?;
        let size = self
            .output
            .as_ref()
            .ok_or("missing native output area")?
            .size;
        // A single argument begins at offset zero in the ABI call layout.
        if selected.layout.size != size
            || selected
                .offset
                .checked_add(size)
                .is_none_or(|end| end > owner_layout.layout.size || end > self.inputs.size)
        {
            return Err("native field input memory bounds".into());
        }
        if !super::machine_inline_type(owner) {
            self.inputs.redact_machine_handles(owner, remaining)?;
        }
        Ok(selected.offset)
    }

    // Only the authorized slot is encoded. The remaining context layout is
    // private zeroed storage; no other slot values are read or exposed.
    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn new_machine_context_input(
        signature: &Signature,
        slots: &Signature,
        slot: u64,
        value: &Value,
        remaining: &mut usize,
    ) -> Result<(Self, usize)> {
        let [ty] = signature.args.as_slice() else {
            return Err("invalid native context input signature".into());
        };
        if slots.result.is_some()
            || slots.args.get(crate::limits::position(slot)) != Some(ty)
            || signature.result.as_ref() != Some(ty)
            || value.ty() != *ty
        {
            return Err("invalid native context input signature".into());
        }
        value.validate()?;
        let layout = call_layout(slots)?.inputs;
        let Shape::Fields(fields) = layout.shape else {
            return Err("invalid native context input layout".into());
        };
        let selected = fields
            .get(crate::limits::position(slot))
            .ok_or("context slot index")?;
        let size = type_layout(ty)?.layout.size;
        if selected.layout.size != size
            || selected
                .offset
                .checked_add(size)
                .is_none_or(|end| end > layout.layout.size)
        {
            return Err("native context input memory bounds".into());
        }
        let mut inputs = Area::new(layout.layout.size, remaining)?;
        let output = Area::new(size, remaining)?;
        inputs.write_fields(
            std::slice::from_ref(selected),
            std::slice::from_ref(value),
            remaining,
        )?;
        if !super::machine_inline_type(ty) {
            inputs.redact_machine_handles_at(ty, selected.offset, *remaining)?;
        }
        Ok((
            Self {
                inputs,
                output: Some(output),
                output_written: false,
                retained: Vec::new(),
            },
            selected.offset,
        ))
    }

    // Internal CPU leaf binding. The owning invocation must remain exclusively
    // borrowed while these pointers are used; no pointer is exposed to Nexa.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn machine_leaf_areas(&mut self) -> Result<(*const u8, *mut u8)> {
        if self.output_written {
            return Err("native output already written".into());
        }
        Ok((
            self.inputs.words.as_ptr().cast(),
            self.output
                .as_mut()
                .map_or(std::ptr::null_mut(), |area| area.words.as_mut_ptr().cast()),
        ))
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn decode_machine_leaf_output(
        &self,
        signature: &Signature,
        remaining: &mut usize,
    ) -> Result<Option<Value>> {
        self.decode_machine_leaf_output_at(signature, 0, remaining)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn decode_machine_leaf_output_at(
        &self,
        signature: &Signature,
        offset: usize,
        remaining: &mut usize,
    ) -> Result<Option<Value>> {
        match &signature.result {
            None => Ok(None),
            Some(ty) if !self.output_written && super::machine_inline_type(ty) => {
                let area = self.output.as_ref().ok_or("missing native output area")?;
                if offset
                    .checked_add(type_layout(ty)?.layout.size)
                    .is_none_or(|end| end > area.size)
                {
                    return Err("native indexed output bounds".into());
                }
                // Normal record materialization trusts already validated
                // inline fields. Raw CPU bytes must be checked first, before
                // a record can be constructed or a result can be published.
                if type_layout(ty)?.shape != Shape::Scalar {
                    area.validate_machine_inline(ty, offset, *remaining)?;
                } else if matches!(ty, Type::Float(_)) {
                    Area::charge(remaining, type_layout(ty)?.layout.size)?;
                }
                Ok(Some(area.value_at(ty, offset, remaining)?))
            }
            Some(_) => Err("invalid native CPU leaf output".into()),
        }
    }

    // A write leaf gets a private output array, not the live collection.
    // Only the checked element view can be addressed by the verified body.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn stage_machine_index_output(
        &mut self,
        signature: &Signature,
        count: usize,
        ordinal: usize,
        remaining: &mut usize,
    ) -> Result<usize> {
        let [ty] = signature.args.as_slice() else {
            return Err("invalid native indexed output signature".into());
        };
        let layout = type_layout(ty)?.layout;
        if self.output_written
            || signature.result.as_ref() != Some(ty)
            || self.output.as_ref().map(|area| area.size) != Some(layout.size)
            || ordinal >= count
        {
            return Err("invalid native indexed output bounds".into());
        }
        let stride = super::align_up(layout.size, layout.align)?;
        let size = count
            .checked_mul(stride)
            .ok_or("native indexed output size overflow")?;
        let offset = ordinal
            .checked_mul(stride)
            .ok_or("native indexed output offset overflow")?;
        if offset.checked_add(layout.size).is_none_or(|end| end > size) {
            return Err("native indexed output bounds".into());
        }
        self.output = Some(Area::new(size, remaining)?);
        Ok(offset)
    }

    // A field write receives a private output record layout. Only the selected
    // field is decoded; the VM preserves all other fields of the original.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn stage_machine_field_output(
        &mut self,
        signature: &Signature,
        owner: &Type,
        field: u64,
        remaining: &mut usize,
    ) -> Result<usize> {
        let [ty] = signature.args.as_slice() else {
            return Err("invalid native field output signature".into());
        };
        if !matches!(owner, Type::Struct(..))
            || owner.field(field)? != *ty
            || signature.result.as_ref() != Some(ty)
            || self.output_written
        {
            return Err("invalid native field output signature".into());
        }
        self.stage_machine_member_output(type_layout(owner)?, field, remaining)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn stage_machine_context_output(
        &mut self,
        signature: &Signature,
        slots: &Signature,
        slot: u64,
        remaining: &mut usize,
    ) -> Result<usize> {
        let [ty] = signature.args.as_slice() else {
            return Err("invalid native context output signature".into());
        };
        if slots.result.is_some()
            || slots.args.get(crate::limits::position(slot)) != Some(ty)
            || signature.result.as_ref() != Some(ty)
            || self.output_written
        {
            return Err("invalid native context output signature".into());
        }
        // Reuse the ABI layout of ordered slots without imposing struct/tuple restrictions.
        self.stage_machine_member_output(call_layout(slots)?.inputs, slot, remaining)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn stage_machine_member_output(
        &mut self,
        layout: super::TypeLayout,
        field: u64,
        remaining: &mut usize,
    ) -> Result<usize> {
        let Shape::Fields(fields) = layout.shape else {
            return Err("invalid native field output layout".into());
        };
        let selected = fields
            .get(crate::limits::position(field))
            .ok_or("field index")?;
        let size = self
            .output
            .as_ref()
            .ok_or("missing native output area")?
            .size;
        if selected.layout.size != size
            || selected
                .offset
                .checked_add(size)
                .is_none_or(|end| end > layout.layout.size)
        {
            return Err("native field output memory bounds".into());
        }
        self.output = Some(Area::new(layout.layout.size, remaining)?);
        Ok(selected.offset)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn check_machine_index_output_transfer(&self, offset: usize) -> Result<()> {
        let output = self.output.as_ref().ok_or("missing native output area")?;
        if self.output_written
            || offset
                .checked_add(self.inputs.size)
                .is_none_or(|end| end > output.size)
        {
            return Err("native indexed output bounds".into());
        }
        for i in 0..self.inputs.size {
            if self.inputs.read::<1>(i)? != output.read::<1>(offset + i)? {
                return Err("native handle transfer result mismatch".into());
            }
        }
        Ok(())
    }

    // Only a private single-value identity transfer may use a masked ABI
    // area. The projected output is never decoded as a handle-bearing value.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn redact_machine_transfer(
        &mut self,
        signature: &Signature,
        remaining: usize,
    ) -> Result<()> {
        let [ty] = signature.args.as_slice() else {
            return Err("invalid native handle transfer signature".into());
        };
        if signature.result.as_ref() != Some(ty)
            || super::machine_inline_type(ty)
            || self.output_written
            || self.output.as_ref().map(|area| area.size) != Some(self.inputs.size)
        {
            return Err("invalid native handle transfer signature".into());
        }
        self.inputs.redact_machine_handles(ty, remaining)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    pub(crate) fn check_machine_transfer(&self) -> Result<()> {
        let output = self.output.as_ref().ok_or("missing native output area")?;
        if self.output_written
            || output.size != self.inputs.size
            || output.words != self.inputs.words
        {
            return Err("native handle transfer result mismatch".into());
        }
        Ok(())
    }

    // Only a complete scalar return can be submitted as raw bytes. Handles
    // and aggregates must use the existing typed, VM-validated output path.
    // Staging is private to the call; no result is published until the caller
    // admits the decoded value and writes it through write_output.
    pub(crate) fn decode_scalar_output(
        &mut self,
        signature: &Signature,
        offset: usize,
        bytes: &[u8],
        remaining: &mut usize,
    ) -> Result<Value> {
        if self.output_written {
            return Err("native output already written".into());
        }
        let ty = signature
            .result
            .as_ref()
            .ok_or("unexpected native result")?;
        let layout = type_layout(ty)?;
        if layout.shape != Shape::Scalar {
            return Err("native raw output requires a scalar".into());
        }
        let output = self.output.as_mut().ok_or("missing native output area")?;
        if offset != 0 || bytes.len() != layout.layout.size || bytes.len() != output.size {
            return Err("native scalar output bounds".into());
        }
        if matches!(ty, Type::Float(_)) {
            Area::charge(remaining, layout.layout.size)?;
        }
        output.write(offset, bytes)?;
        output.value_at(ty, offset, remaining)
    }

    pub(crate) fn write_output(
        &mut self,
        signature: &Signature,
        value: &Value,
        remaining: &mut usize,
    ) -> Result<()> {
        if self.output_written {
            return Err("native output already written".into());
        }
        let ty = signature
            .result
            .as_ref()
            .ok_or("unexpected native result")?;
        if &value.ty() != ty {
            return Err("native result type mismatch".into());
        }
        value.validate()?;
        let output = self.output.as_mut().ok_or("missing native output area")?;
        output.write_fields(
            &[super::FieldLayout {
                offset: 0,
                layout: type_layout(ty)?.layout,
            }],
            std::slice::from_ref(value),
            remaining,
        )?;
        self.output_written = true;
        Ok(())
    }

    pub(crate) fn result(
        &self,
        signature: &Signature,
        remaining: &mut usize,
    ) -> Result<Option<Value>> {
        match &signature.result {
            None => Ok(None),
            Some(ty) if self.output_written => Ok(Some(
                self.output
                    .as_ref()
                    .ok_or("missing native output area")?
                    .value_at(ty, 0, remaining)?,
            )),
            Some(_) => Err("native output not initialized".into()),
        }
    }
}

/// Handle indices are relative to one ABI area, never to the VM arena.
/// Selecting the area is part of the internal native call context.
pub(crate) enum NativeHandleSource<'a> {
    Input(&'a CallStorage),
    Output(&'a CallStorage),
    Record(&'a Storage),
}

impl<'a> NativeHandleSource<'a> {
    pub(crate) fn handle(self, token: u64, ty: &Type) -> Result<Option<&'a Value>> {
        let area = match self {
            Self::Input(call) => &call.inputs,
            Self::Output(call) => call.output.as_ref().ok_or("missing native output area")?,
            Self::Record(record) => &record.area,
        };
        match ty {
            Type::Reference(_) if token == 0 => Ok(None),
            Type::Reference(_) | Type::String | Type::Error | Type::Slice(_) | Type::Map(..) => {
                Ok(Some(area.handle(token, ty)?))
            }
            _ => Err("expected native handle type".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FloatWidth, ReferenceType};

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[test]
    fn machine_inline_output_validates_raw_record_fields_before_publication() {
        let ty = Type::Struct(
            "CpuRecord".into(),
            vec![
                ("flag".into(), Type::Bool),
                ("number".into(), Type::Float(FloatWidth::F128)),
            ]
            .into(),
        );
        let signature = Signature {
            args: vec![],
            result: Some(ty.clone()),
        };
        let mut remaining = usize::MAX;
        let mut storage = CallStorage::new(&signature, &[], &mut remaining).unwrap();
        let area = storage.output.as_mut().unwrap();
        area.write(0, &[2]).unwrap();
        assert!(storage
            .decode_machine_leaf_output(&signature, &mut remaining)
            .unwrap_err()
            .contains("invalid native bool"));
        assert!(!storage.output_written);
        storage.output.as_mut().unwrap().write(0, &[1]).unwrap();
        // Binary128 exponent all ones, nonfinite value.
        storage
            .output
            .as_mut()
            .unwrap()
            .write(22, &[0xff, 0x7f])
            .unwrap();
        assert!(storage
            .decode_machine_leaf_output(&signature, &mut remaining)
            .is_err());
        storage.output.as_mut().unwrap().write(22, &[0, 0]).unwrap();
        let value = Value::record(
            ty,
            vec![
                Value::Bool(true),
                Value::Float(FloatWidth::F128, vec![0; 16].into()),
            ],
        )
        .unwrap();
        assert_eq!(
            storage
                .decode_machine_leaf_output(&signature, &mut remaining)
                .unwrap(),
            Some(value.clone())
        );
        assert!(storage
            .decode_machine_leaf_output(&signature, &mut 63)
            .is_err());
        assert!(storage.result(&signature, &mut remaining).is_err());
        storage
            .write_output(&signature, &value, &mut remaining)
            .unwrap();
        assert_eq!(
            storage.result(&signature, &mut remaining).unwrap(),
            Some(value)
        );
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[test]
    fn machine_inline_output_rejects_handles_and_invalid_optional_tags() {
        let ty = Type::Array(2, Arc::new(Type::Optional(Arc::new(Type::Byte))));
        let signature = Signature {
            args: vec![],
            result: Some(ty.clone()),
        };
        let mut remaining = usize::MAX;
        let mut storage = CallStorage::new(&signature, &[], &mut remaining).unwrap();
        storage
            .output
            .as_mut()
            .unwrap()
            .write(0, &[1, 42, 2, 0])
            .unwrap();
        assert!(storage
            .decode_machine_leaf_output(&signature, &mut remaining)
            .is_err());
        storage.output.as_mut().unwrap().write(2, &[0]).unwrap();
        let expected = Value::Sequence(
            ty,
            vec![
                Value::Optional(
                    Type::Optional(Arc::new(Type::Byte)),
                    Some(Arc::new(Value::Byte(42))),
                ),
                Value::Optional(Type::Optional(Arc::new(Type::Byte)), None),
            ]
            .into(),
        );
        assert_eq!(
            storage
                .decode_machine_leaf_output(&signature, &mut remaining)
                .unwrap(),
            Some(expected)
        );
        let signature = Signature {
            args: vec![],
            result: Some(Type::String),
        };
        let storage = CallStorage::new(&signature, &[], &mut remaining).unwrap();
        assert!(storage
            .decode_machine_leaf_output(&signature, &mut remaining)
            .is_err());
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[test]
    fn machine_index_transfer_masks_all_elements_and_checks_selected_bytes() {
        let ty = Type::Optional(Arc::new(Type::String));
        let array = Type::Array(2, Arc::new(ty.clone()));
        let value = Value::make(
            array.clone(),
            vec![
                Value::make(ty.clone(), vec![Value::text("first").unwrap()]).unwrap(),
                Value::make(ty.clone(), vec![Value::text("second").unwrap()]).unwrap(),
            ],
        )
        .unwrap();
        let signature = Signature {
            args: vec![array],
            result: Some(ty),
        };
        let mut remaining = usize::MAX;
        let mut storage =
            CallStorage::new(&signature, std::slice::from_ref(&value), &mut remaining).unwrap();
        assert_ne!(storage.inputs.read::<8>(8).unwrap(), [0; 8]);
        assert_ne!(storage.inputs.read::<8>(24).unwrap(), [0; 8]);
        assert!(storage
            .machine_array_index_offset(&signature, 1, 16)
            .is_err());
        assert!(storage
            .redact_machine_index_transfer(&signature, -1, remaining)
            .is_err());
        assert!(storage
            .redact_machine_index_transfer(&signature, 2, remaining)
            .is_err());
        assert!(storage
            .redact_machine_index_transfer(&signature, 1, 0)
            .is_err());
        let offset = storage
            .redact_machine_index_transfer(&signature, 1, remaining)
            .unwrap();
        assert_eq!(offset, 16);
        assert_eq!(storage.inputs.read::<8>(8).unwrap(), [0; 8]);
        assert_eq!(storage.inputs.read::<8>(24).unwrap(), [0; 8]);
        let expected = storage.inputs.read::<16>(offset).unwrap();
        storage
            .output
            .as_mut()
            .unwrap()
            .write(0, &expected)
            .unwrap();
        storage.check_machine_index_transfer(offset).unwrap();
        storage.output.as_mut().unwrap().write(8, &[1]).unwrap();
        assert!(storage.check_machine_index_transfer(offset).is_err());
        assert!(storage.check_machine_index_transfer(usize::MAX).is_err());
        assert_eq!(storage.inputs.handles.len(), 2);
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[test]
    fn machine_index_output_checks_budget_and_unaligned_element_view() {
        let signature = Signature {
            args: vec![Type::Byte],
            result: Some(Type::Byte),
        };
        let mut remaining = usize::MAX;
        let mut storage = CallStorage::new(&signature, &[Value::Byte(42)], &mut remaining).unwrap();
        assert!(storage
            .stage_machine_index_output(&signature, 3, 3, &mut remaining)
            .is_err());
        assert!(storage
            .stage_machine_index_output(&signature, 3, 1, &mut 0)
            .is_err());
        let offset = storage
            .stage_machine_index_output(&signature, 3, 1, &mut remaining)
            .unwrap();
        assert_eq!(offset, 1);
        storage
            .output
            .as_mut()
            .unwrap()
            .write(offset, &[42])
            .unwrap();
        assert_eq!(
            storage
                .decode_machine_leaf_output_at(&signature, offset, &mut remaining)
                .unwrap(),
            Some(Value::Byte(42))
        );
        assert!(storage
            .decode_machine_leaf_output_at(&signature, 3, &mut remaining)
            .is_err());
        assert_eq!(
            storage.output.as_ref().unwrap().read::<3>(0).unwrap(),
            [0, 42, 0]
        );
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[test]
    fn machine_handle_transfer_masks_nested_slots_and_rejects_modified_output() {
        let optional = Type::Optional(Arc::new(Type::String));
        let array = Type::Array(2, Arc::new(optional.clone()));
        let ty = Type::Struct(
            "Projected".into(),
            vec![("n".into(), Type::Int), ("items".into(), array.clone())].into(),
        );
        let items = Value::Sequence(
            array,
            vec![
                Value::Optional(
                    optional.clone(),
                    Some(Arc::new(Value::text("kept").unwrap())),
                ),
                Value::Optional(optional, None),
            ]
            .into(),
        );
        let value = Value::record(ty.clone(), vec![Value::Int(42), items]).unwrap();
        let signature = Signature {
            args: vec![ty.clone()],
            result: Some(ty),
        };
        let mut remaining = usize::MAX;
        let mut storage =
            CallStorage::new(&signature, std::slice::from_ref(&value), &mut remaining).unwrap();
        assert_ne!(storage.inputs.read::<8>(16).unwrap(), [0; 8]);
        assert!(storage.redact_machine_transfer(&signature, 0).is_err());
        storage
            .redact_machine_transfer(&signature, remaining)
            .unwrap();
        let mut projected = [0; 40];
        storage.read_input_bytes(0, &mut projected).unwrap();
        assert_eq!(projected[0], 42);
        assert_eq!(projected[8], 1);
        assert!(projected
            .iter()
            .enumerate()
            .all(|(i, byte)| i == 0 || i == 8 || *byte == 0));
        assert_eq!(storage.inputs.handles.len(), 1);
        storage
            .output
            .as_mut()
            .unwrap()
            .write(0, &projected)
            .unwrap();
        storage.check_machine_transfer().unwrap();
        storage.output.as_mut().unwrap().write(16, &[1]).unwrap();
        assert!(storage.check_machine_transfer().is_err());
        storage.output.as_mut().unwrap().write(16, &[0]).unwrap();
        storage.output.as_mut().unwrap().write(0, &[43]).unwrap();
        assert!(storage.check_machine_transfer().is_err());
        assert!(storage
            .decode_machine_leaf_output(&signature, &mut remaining)
            .is_err());
        storage
            .write_output(&signature, &value, &mut remaining)
            .unwrap();
        assert_eq!(
            storage.result(&signature, &mut remaining).unwrap(),
            Some(value)
        );
    }

    #[test]
    fn native_call_byte_access_checks_logical_bounds_and_initialization() {
        let signature = Signature {
            args: vec![Type::Byte],
            result: Some(Type::Byte),
        };
        let mut remaining = usize::MAX;
        let mut storage = CallStorage::new(&signature, &[Value::Byte(42)], &mut remaining).unwrap();
        let mut byte = [0];
        storage.read_input_bytes(0, &mut byte).unwrap();
        assert_eq!(byte, [42]);
        assert!(storage.read_input_bytes(1, &mut byte).is_err());
        assert!(storage.read_input_bytes(usize::MAX, &mut byte).is_err());
        assert_eq!(byte, [42]);
        assert!(storage.read_output_bytes(0, &mut byte).is_err());
        assert!(storage
            .decode_scalar_output(&signature, 1, &[7], &mut remaining)
            .is_err());
        assert!(storage
            .decode_scalar_output(&signature, 0, &[7, 8], &mut remaining)
            .is_err());
        let value = storage
            .decode_scalar_output(&signature, 0, &[7], &mut remaining)
            .unwrap();
        assert_eq!(value, Value::Byte(7));
        assert!(storage.result(&signature, &mut remaining).is_err());
        storage
            .write_output(&signature, &value, &mut remaining)
            .unwrap();
        storage.read_output_bytes(0, &mut byte).unwrap();
        assert_eq!(byte, [7]);
        assert!(storage.read_output_bytes(1, &mut byte).is_err());
        assert!(storage
            .decode_scalar_output(&signature, 0, &[8], &mut remaining)
            .is_err());
        assert_eq!(
            storage.result(&signature, &mut remaining).unwrap(),
            Some(Value::Byte(7))
        );
    }

    #[test]
    fn native_raw_output_rejects_invalid_scalars_handles_and_missing_output() {
        let mut remaining = usize::MAX;
        for (result, bytes) in [
            (Some(Type::Bool), &[2u8][..]),
            (Some(Type::String), &[0u8; 8][..]),
            (None, &[][..]),
        ] {
            let signature = Signature {
                args: vec![],
                result,
            };
            let mut storage = CallStorage::new(&signature, &[], &mut remaining).unwrap();
            assert!(storage
                .decode_scalar_output(&signature, 0, bytes, &mut remaining)
                .is_err());
            assert!(!storage.output_written);
        }
    }

    #[test]
    fn native_nested_scalar_access_preserves_other_bytes_handles_and_budget() {
        let inner_ty = Type::Struct(
            "NativeInner".into(),
            vec![("n".into(), Type::Int), ("text".into(), Type::String)].into(),
        );
        let outer_ty = Type::Struct(
            "NativeOuter".into(),
            vec![
                ("tag".into(), Type::Byte),
                ("inner".into(), inner_ty.clone()),
                ("flag".into(), Type::Bool),
            ]
            .into(),
        );
        let text = Value::text("retained").unwrap();
        let inner = Value::record(inner_ty, vec![Value::Int(-7), text.clone()]).unwrap();
        let original =
            Value::record(outer_ty, vec![Value::Byte(5), inner, Value::Bool(true)]).unwrap();
        let Value::Record(_, storage) = &original else {
            panic!("expected record");
        };
        let mut remaining = 0;
        assert_eq!(
            storage.native_read_scalar(&[1, 0], &mut remaining).unwrap(),
            Value::Int(-7)
        );
        assert_eq!(remaining, 0);
        assert_eq!(
            storage.native_field_handle(&[1, 1]).unwrap(),
            (&Type::String, 1)
        );
        for path in [&[][..], &[3][..], &[0, 0][..], &[1][..], &[1, 1][..]] {
            assert!(storage.native_read_scalar(path, &mut remaining).is_err());
        }
        assert!(storage.native_field_handle(&[1, 0]).is_err());
        let required = storage.allocated_bytes() + 64;
        let mut remaining = required - 1;
        assert!(storage
            .native_scalar_replacement(&[1, 0], &Value::Int(42), &mut remaining)
            .is_err());
        assert_eq!(remaining, required - 1);
        let mut remaining = required;
        assert!(storage
            .native_scalar_replacement(&[1, 0], &Value::Byte(42), &mut remaining)
            .is_err());
        assert_eq!(remaining, required);
        let updated = storage
            .native_scalar_replacement(&[1, 0], &Value::Int(42), &mut remaining)
            .unwrap();
        assert_eq!(remaining, 0);
        assert_eq!(updated.area.read::<8>(8).unwrap(), 42i64.to_le_bytes());
        assert_eq!(storage.area.read::<8>(8).unwrap(), (-7i64).to_le_bytes());
        assert_eq!(
            updated.area.read::<8>(0).unwrap(),
            storage.area.read::<8>(0).unwrap()
        );
        assert_eq!(
            updated.area.read::<8>(16).unwrap(),
            storage.area.read::<8>(16).unwrap()
        );
        assert_eq!(
            updated.area.read::<8>(24).unwrap(),
            storage.area.read::<8>(24).unwrap()
        );
        assert_eq!(updated.handles(), &[text]);
        assert_eq!(updated.inline_cost(), storage.inline_cost());
        assert_eq!(
            updated.native_read_scalar(&[1, 0], &mut remaining).unwrap(),
            Value::Int(42)
        );
    }

    #[test]
    fn native_scalar_access_validates_all_existing_scalar_representations() {
        let int_enum = Type::Enum(
            "IntChoice".into(),
            EnumBase::Int,
            vec![("First".into(), -1), ("Second".into(), 5)].into(),
        );
        let byte_enum = Type::Enum(
            "ByteChoice".into(),
            EnumBase::Byte,
            vec![("First".into(), 0), ("Second".into(), 255)].into(),
        );
        let mut pairs = vec![
            (Value::Int(0), Value::Int(-19)),
            (Value::Byte(0), Value::Byte(255)),
            (Value::Bool(false), Value::Bool(true)),
            (Value::float(0.0).unwrap(), Value::float(1.5).unwrap()),
            (
                Value::Enum(int_enum.clone(), -1),
                Value::Enum(int_enum.clone(), 5),
            ),
            (
                Value::Enum(byte_enum.clone(), 0),
                Value::Enum(byte_enum, 255),
            ),
        ];
        for w in FloatWidth::ALL {
            let mut raw = vec![0; w.bytes()];
            raw[0] = 1;
            pairs.push((
                Value::Float(w, vec![0; w.bytes()].into()),
                Value::Float(w, raw.into()),
            ));
        }
        let ty = Type::Struct(
            "NativeScalars".into(),
            pairs
                .iter()
                .enumerate()
                .map(|(i, (a, _))| (format!("field{i}"), a.ty()))
                .collect::<Vec<_>>()
                .into(),
        );
        let mut storage = Storage::from_fields(
            &ty,
            &pairs.iter().map(|(a, _)| a.clone()).collect::<Vec<_>>(),
            &mut { usize::MAX },
        )
        .unwrap();
        for (i, (a, b)) in pairs.iter().enumerate() {
            let mut remaining = usize::MAX;
            assert_eq!(
                storage.native_read_scalar(&[i], &mut remaining).unwrap(),
                *a
            );
            storage = storage
                .native_scalar_replacement(&[i], b, &mut remaining)
                .unwrap();
            assert_eq!(
                storage.native_read_scalar(&[i], &mut remaining).unwrap(),
                *b
            );
        }
        assert!(storage
            .native_scalar_replacement(&[4], &Value::Enum(int_enum, 3), &mut { usize::MAX })
            .is_err());
        assert!(storage.native_read_scalar(&[6], &mut { 0 }).is_err());
    }

    #[test]
    fn native_call_areas_use_signature_offsets_and_one_budget() {
        let ty = Type::Struct(
            "CallRecord".into(),
            vec![("text".into(), Type::String), ("n".into(), Type::Int)].into(),
        );
        let text = Value::text("nested").unwrap();
        let record = Value::record(ty.clone(), vec![text.clone(), Value::Int(-7)]).unwrap();
        let signature = Signature {
            args: vec![Type::Byte, Type::String, ty],
            result: Some(Type::Bool),
        };
        let first = Value::text("first").unwrap();
        let args = [Value::Byte(5), first.clone(), record];
        // 32 input bytes, 8 allocated output bytes and two 64-byte handle slots.
        let required = 32 + 8 + 2 * 64;
        for available in [39, required - 1] {
            let mut remaining = available;
            assert!(CallStorage::new(&signature, &args, &mut remaining).is_err());
            assert_eq!(remaining, available);
        }
        let mut remaining = required;
        let call = CallStorage::new(&signature, &args, &mut remaining).unwrap();
        assert_eq!(remaining, 0);
        assert_eq!(call.inputs.size, 32);
        assert_eq!(call.inputs.words.len(), 4);
        assert_eq!((call.inputs.words.as_ptr() as usize) % 8, 0);
        assert_eq!(call.inputs.read::<8>(0).unwrap(), [5, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(call.inputs.read::<8>(8).unwrap(), 1u64.to_le_bytes());
        assert_eq!(call.inputs.read::<8>(16).unwrap(), 2u64.to_le_bytes());
        assert_eq!(call.inputs.read::<8>(24).unwrap(), (-7i64).to_le_bytes());
        assert_eq!(call.inputs.handles, vec![first, text]);
        let output = call.output.as_ref().unwrap();
        assert_eq!(output.size, 1);
        assert_eq!(output.words.len(), 1);
        assert_eq!((output.words.as_ptr() as usize) % 8, 0);
        assert_eq!(output.read::<1>(0).unwrap(), [0]);
        assert!(output.read::<1>(1).is_err());
        assert!(output.handles.is_empty());
    }

    #[test]
    fn native_call_output_is_typed_initialized_and_uses_its_own_handles() {
        let signature = Signature {
            args: vec![Type::String],
            result: Some(Type::String),
        };
        let input = Value::text("input").unwrap();
        let output = Value::text("output").unwrap();
        let mut remaining = 144; // 16 area bytes, two handle slots of 64 each.
        let mut call =
            CallStorage::new(&signature, std::slice::from_ref(&input), &mut remaining).unwrap();
        assert_eq!(call.argument(&signature, 0, &mut remaining).unwrap(), input);
        assert!(call.result(&signature, &mut remaining).is_err());
        assert!(call
            .write_output(&signature, &Value::Bool(true), &mut remaining)
            .is_err());
        call.write_output(&signature, &output, &mut remaining)
            .unwrap();
        assert_eq!(remaining, 0);
        assert_eq!(
            call.result(&signature, &mut remaining).unwrap(),
            Some(output.clone())
        );
        assert_eq!(
            NativeHandleSource::Input(&call)
                .handle(1, &Type::String)
                .unwrap(),
            Some(&input)
        );
        assert_eq!(
            NativeHandleSource::Output(&call)
                .handle(1, &Type::String)
                .unwrap(),
            Some(&output)
        );
        assert!(call
            .write_output(&signature, &output, &mut remaining)
            .is_err());
    }

    #[test]
    fn native_call_allocation_handles_empty_and_invalid_signatures() {
        let mut remaining = 0;
        let empty = CallStorage::new(
            &Signature {
                args: vec![],
                result: None,
            },
            &[],
            &mut remaining,
        )
        .unwrap();
        assert!(empty.inputs.words.is_empty());
        assert!(empty.output.is_none());
        assert_eq!(remaining, 0);
        let signature = Signature {
            args: vec![Type::Int],
            result: None,
        };
        let mut remaining = 8;
        assert!(CallStorage::new(&signature, &[], &mut remaining).is_err());
        assert!(CallStorage::new(&signature, &[Value::Bool(true)], &mut remaining).is_err());
        assert_eq!(remaining, 8);
        let single = CallStorage::new(&signature, &[Value::Int(3)], &mut remaining).unwrap();
        assert_eq!(single.inputs.read::<8>(0).unwrap(), 3i64.to_le_bytes());
        assert!(single.output.is_none());
        assert_eq!(remaining, 0);
        assert!(Area::allocation_size(usize::MAX).is_err());
    }

    /** The shortcut for records without handles must not change a byte or a cost. */
    #[test]
    fn whole_record_copy_equals_the_member_walk() {
        let color = Type::Enum(
            "Color".into(),
            EnumBase::Byte,
            vec![("Red".into(), 3)].into(),
        );
        let inner_ty = Type::Struct(
            "Inner".into(),
            vec![
                ("flag".into(), Type::Bool),
                ("wide".into(), Type::Float(FloatWidth::F128)),
                ("plain".into(), Type::Float64),
                ("color".into(), color.clone()),
                ("some".into(), Type::Optional(Arc::new(Type::Int))),
                ("none".into(), Type::Optional(Arc::new(Type::Byte))),
                ("list".into(), Type::Array(70, Arc::new(Type::Byte))),
                (
                    "pair".into(),
                    Type::Tuple(vec![Type::Byte, Type::Int].into()),
                ),
            ]
            .into(),
        );
        let inner = Value::record(
            inner_ty.clone(),
            vec![
                Value::Bool(true),
                Value::zero(Type::Float(FloatWidth::F128)),
                Value::float(2.5).unwrap(),
                Value::Enum(color, 3),
                Value::make(Type::Optional(Arc::new(Type::Int)), vec![Value::Int(-9)]).unwrap(),
                Value::zero(Type::Optional(Arc::new(Type::Byte))),
                Value::zero(Type::Array(70, Arc::new(Type::Byte))),
                Value::make(
                    Type::Tuple(vec![Type::Byte, Type::Int].into()),
                    vec![Value::Byte(1), Value::Int(2)],
                )
                .unwrap(),
            ],
        )
        .unwrap();
        let Value::Record(_, storage) = &inner else {
            panic!("expected record")
        };
        assert!(storage.area.handles.is_empty());
        let size = storage.area.size;
        let mut remaining = usize::MAX;
        for offset in [0, 1, 16] {
            let mut walked = Area::new(size + offset, &mut remaining).unwrap();
            let mut copied = Area::new(size + offset, &mut remaining).unwrap();
            walked
                .copy_inline(&storage.area, &inner_ty, 0, offset, &mut remaining, None)
                .unwrap();
            copied
                .copy_record(&storage.area, &inner_ty, offset, &mut remaining)
                .unwrap();
            assert_eq!(walked, copied);
            assert_eq!(copied.inline_cost, storage.area.inline_cost);
        }
    }

    #[test]
    fn actual_record_bytes_match_layout_and_round_trip() {
        let ty = Type::Struct(
            "Record".into(),
            vec![
                ("a".into(), Type::Byte),
                ("b".into(), Type::Int),
                ("c".into(), Type::Bool),
            ]
            .into(),
        );
        let fields = vec![Value::Byte(7), Value::Int(-42), Value::Bool(true)];
        let value = Value::record(ty, fields.clone()).unwrap();
        let Value::Record(_, storage) = &value else {
            panic!("expected record")
        };
        assert_eq!(storage.allocated_bytes(), 24);
        assert_eq!(storage.area.read::<8>(0).unwrap(), [7, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(storage.area.read::<8>(8).unwrap(), (-42i64).to_le_bytes());
        assert_eq!(
            storage.area.read::<8>(16).unwrap(),
            [1, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(storage.fields().unwrap(), fields);
        assert!(storage.area.read::<1>(24).is_err());
        assert_eq!((storage.area.words.as_ptr() as usize) % 8, 0);
    }

    #[test]
    fn nested_arrays_optionals_wide_float_and_dynamic_slots_round_trip() {
        let opt = Type::Optional(Arc::new(Type::String));
        let array = Type::Array(2, Arc::new(opt.clone()));
        let reference = ReferenceType::HostSubscription;
        let ty = Type::Struct(
            "Nested".into(),
            vec![
                ("array".into(), array.clone()),
                ("wide".into(), Type::Float(FloatWidth::F512)),
                ("reference".into(), Type::Reference(reference.clone())),
            ]
            .into(),
        );
        let fields = vec![
            Value::Sequence(
                array,
                vec![
                    Value::Optional(opt.clone(), Some(Arc::new(Value::String("text".into())))),
                    Value::Optional(opt, None),
                ]
                .into(),
            ),
            Value::Float(FloatWidth::F512, vec![0; 64].into()),
            Value::NullReference(reference),
        ];
        let value = Value::record(ty, fields.clone()).unwrap();
        let Value::Record(_, storage) = &value else {
            panic!("expected record")
        };
        assert_eq!(storage.handles(), &[Value::String("text".into())]);
        assert_eq!(storage.fields().unwrap(), fields);
    }

    #[test]
    fn regular_nested_records_remap_handles_and_preserve_value_equality() {
        let inner_ty = Type::Struct(
            "Inner".into(),
            vec![("text".into(), Type::String), ("n".into(), Type::Int)].into(),
        );
        let outer_ty = Type::Struct(
            "Outer".into(),
            vec![
                ("label".into(), Type::String),
                ("child".into(), inner_ty.clone()),
            ]
            .into(),
        );
        let inner = Value::record(
            inner_ty.clone(),
            vec![Value::text("inner").unwrap(), Value::Int(7)],
        )
        .unwrap();
        let outer = Value::make(
            outer_ty.clone(),
            vec![Value::text("outer").unwrap(), inner.clone()],
        )
        .unwrap();
        let Value::Record(_, storage) = &outer else {
            panic!("expected record")
        };
        assert_eq!(
            storage.handles(),
            &[Value::text("outer").unwrap(), Value::text("inner").unwrap()]
        );
        assert_eq!(storage.area.read::<8>(0).unwrap(), 1u64.to_le_bytes());
        assert_eq!(storage.area.read::<8>(8).unwrap(), 2u64.to_le_bytes());
        assert_eq!(storage.field(1).unwrap(), inner);
        assert_eq!(storage.field(0).unwrap(), Value::text("outer").unwrap());
        assert!(storage.field(2).is_err());
        let independent = Value::record(
            outer_ty,
            vec![
                Value::text("outer").unwrap(),
                Value::record(
                    inner_ty.clone(),
                    vec![Value::text("inner").unwrap(), Value::Int(7)],
                )
                .unwrap(),
            ],
        )
        .unwrap();
        assert_eq!(outer, independent);
        assert!(Value::record(inner_ty, vec![Value::Int(7), Value::Int(7)]).is_err());
    }

    #[test]
    fn record_storage_budget_charges_aligned_bytes_and_handle_slots() {
        let ty = Type::Struct("Budget".into(), vec![("text".into(), Type::String)].into());
        let value = Value::text("text").unwrap();
        let required = Storage::allocation_size(&ty).unwrap() + 64;
        let mut remaining = required - 1;
        assert!(
            Value::record_with_storage_budget(ty.clone(), vec![value.clone()], &mut remaining)
                .is_err()
        );
        let mut remaining = required;
        let record =
            Value::record_with_storage_budget(ty.clone(), vec![value.clone()], &mut remaining)
                .unwrap();
        assert_eq!(remaining, 0);
        assert_eq!(record, Value::record(ty, vec![value]).unwrap());
    }

    #[test]
    fn materializing_nested_record_fields_shares_one_storage_allowance() {
        let inner = Type::Struct("InnerBudget".into(), vec![("n".into(), Type::Int)].into());
        let outer = Type::Struct(
            "OuterBudget".into(),
            vec![("a".into(), inner.clone()), ("b".into(), inner.clone())].into(),
        );
        let inner_value = Value::record(inner.clone(), vec![Value::Int(3)]).unwrap();
        let value = Value::record(outer, vec![inner_value.clone(), inner_value.clone()]).unwrap();
        let Value::Record(_, storage) = value else {
            panic!("expected record")
        };
        let size = Storage::allocation_size(&inner).unwrap();
        let mut remaining = 2 * size - 1;
        assert!(storage.fields_with_storage_budget(&mut remaining).is_err());
        let mut remaining = 2 * size;
        assert_eq!(
            storage.fields_with_storage_budget(&mut remaining).unwrap(),
            vec![inner_value.clone(), inner_value]
        );
        assert_eq!(remaining, 0);
    }

    #[test]
    fn zero_record_reserves_optional_inline_storage_before_allocating() {
        let array = Type::Array(128, Arc::new(Type::Int));
        let optional = Type::Optional(Arc::new(array));
        let ty = Type::Struct(
            "OptionalArray".into(),
            vec![("data".into(), optional.clone())].into(),
        );
        let size = Storage::allocation_size(&ty).unwrap();
        let mut budget = size - 1;
        assert!(Value::try_zero_with_storage_budget(ty.clone(), &mut budget).is_err());
        let mut budget = size;
        let zero = Value::try_zero_with_storage_budget(ty, &mut budget).unwrap();
        assert_eq!(budget, 0);
        assert!(zero.logical_size() >= size);
        let Value::Record(_, storage) = &zero else {
            panic!("expected record")
        };
        assert_eq!(storage.field(0).unwrap(), Value::Optional(optional, None));
    }
}
