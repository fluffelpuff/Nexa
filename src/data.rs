//! Bounded immutable, strongly typed aggregate values. Collection updates return a new value.
use crate::*;
use std::{cmp::Ordering, collections::BTreeSet, sync::Arc};
/// Nominal reference to a versioned execution descriptor. `None` denotes this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescriptorRef {
    pub module: Option<String>,
    pub name: String,
    pub version: SymbolVersion,
}

/// Type of an opaque execution reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReferenceType {
    Context(DescriptorRef),
    VStack(DescriptorRef),
    Callable {
        asynchronous: bool,
        signature: Arc<Signature>,
    },
    HostSubscription,
    NsiSubscription,
    /// A VM-owned TCP client connection, never a serializable host handle.
    TcpConnection,
    /// A VM-owned connected UDP client socket.
    UdpSocket,
    /// Opaque TLS client connection.
    TlsConnection,
    /// Opaque WebSocket client connection.
    WebSocketConnection,
    /// Opaque SSH client session and session channel.
    SshConnection,
    SshChannel,
    WebRtcPeerConnection,
    WebRtcDataChannel,
    /// A program started through `std/process`.
    Process,
    /// VM-owned identity of a concrete struct instance, separate from record values.
    StructInstance(Arc<Type>),
}

/// Existing integer representation of a nominal enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnumBase {
    Int,
    Byte,
}
impl EnumBase {
    pub fn ty(self) -> Type {
        match self {
            Self::Int => Type::Int,
            Self::Byte => Type::Byte,
        }
    }
    pub fn contains(self, n: i64) -> bool {
        self == Self::Int || u8::try_from(n).is_ok()
    }
}

/// The logical size of every value of type `ty`, where they all cost the same.
fn flat_size(ty: &Type) -> Option<usize> {
    match ty {
        Type::Int | Type::Byte | Type::Bool | Type::Float64 | Type::Enum(..) => Some(64),
        Type::Float(width) => Some(64 + width.bytes()),
        _ => None,
    }
}

/// Structural and nominal type descriptors used by the compiler, verifier and wire codec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    /// Signed 64-bit integer.
    Int,
    /// Unsigned 8-bit integer.
    Byte,
    /// Finite binary64 floating-point number.
    Float64,
    Float(FloatWidth),
    /// Boolean value.
    Bool,
    /// UTF-8 text.
    String,
    /// Optional error message represented by the error type.
    Error,
    /// Fixed ordered sequence of member types.
    Tuple(Arc<[Type]>),
    /// Fixed element count and shared element type.
    Array(u64, Arc<Type>),
    /// Variable-length sequence of one element type.
    Slice(Arc<Type>),
    /// Ordered collection with a key type and a value type.
    Map(Arc<Type>, Arc<Type>),
    /// Type of the value present when the optional is not empty.
    Optional(Arc<Type>),
    /// Nominal name and ordered field declarations.
    Struct(String, Arc<[(String, Type)]>),
    Reference(ReferenceType),
    /// Nominal enum identity, integer representation, and declared members.
    Enum(String, EnumBase, Arc<[(String, i64)]>),
}
impl Type {
    /// Returns `true` for primitive scalar types supported by host UI properties.
    pub fn scalar(&self) -> bool {
        matches!(
            self,
            Self::Int | Self::Byte | Self::Float64 | Self::Float(_) | Self::Bool | Self::String
        )
    }

    /// Returns `true` for types permitted as ordered map keys: integer, byte,
    /// string, and boolean. Floating-point and aggregate keys are excluded.
    pub fn key(&self) -> bool {
        matches!(self, Self::Int | Self::Byte | Self::String | Self::Bool)
    }

    /// Validates the type tree iteratively, retaining format and field invariants.
    pub fn validate(&self) -> Result<()> {
        let mut pending = vec![self];
        while let Some(t) = pending.pop() {
            match t {
                Type::Int
                | Type::Byte
                | Type::Float64
                | Type::Float(_)
                | Type::Bool
                | Type::String
                | Type::Error => {}
                Type::Enum(name, base, members) => {
                    if !valid_name(name) || members.is_empty() {
                        return Err("invalid enum type".into());
                    }
                    let mut names = BTreeSet::new();
                    let mut values = BTreeSet::new();
                    for (member, value) in members.iter() {
                        if !valid_name(member)
                            || !names.insert(member)
                            || !values.insert(*value)
                            || !base.contains(*value)
                        {
                            return Err("invalid or duplicate enum member".into());
                        }
                    }
                }
                Type::Reference(ReferenceType::Context(id) | ReferenceType::VStack(id)) => {
                    if !valid_name(&id.name)
                        || id
                            .module
                            .as_deref()
                            .is_some_and(|p| !valid_import_path(p) || stdlib::reserved_path(p))
                    {
                        return Err("invalid reference descriptor identity".into());
                    }
                }
                Type::Reference(
                    ReferenceType::HostSubscription
                    | ReferenceType::NsiSubscription
                    | ReferenceType::TcpConnection
                    | ReferenceType::UdpSocket
                    | ReferenceType::TlsConnection
                    | ReferenceType::WebSocketConnection
                    | ReferenceType::SshConnection
                    | ReferenceType::SshChannel
                    | ReferenceType::WebRtcPeerConnection
                    | ReferenceType::WebRtcDataChannel
                    | ReferenceType::Process,
                ) => {}
                Type::Reference(ReferenceType::StructInstance(owner)) => {
                    if !matches!(owner.as_ref(), Type::Struct(..)) {
                        return Err("struct instance reference requires a concrete struct".into());
                    }
                    pending.push(owner);
                }
                Type::Reference(ReferenceType::Callable { signature, .. }) => {
                    pending.extend(signature.result.iter());
                    pending.extend(signature.args.iter().rev());
                }
                Type::Tuple(ts) => {
                    if ts.len() < 2 {
                        return Err("tuple arity".into());
                    }
                    pending.extend(ts.iter().rev());
                }
                Type::Array(_, element) | Type::Slice(element) | Type::Optional(element) => {
                    pending.push(element);
                }
                Type::Map(key, value) => {
                    if !key.key() {
                        return Err("invalid map key type".into());
                    }
                    pending.push(value);
                    pending.push(key);
                }
                Type::Struct(name, fields) => {
                    if !valid_name(name) {
                        return Err("invalid struct type".into());
                    }
                    let mut names = BTreeSet::new();
                    for (field, _) in fields.iter() {
                        if !valid_name(field)
                            || field.starts_with("_nexa_param_")
                            || field.starts_with("_nexa_arg_")
                            || !names.insert(field)
                        {
                            return Err("invalid struct field".into());
                        }
                    }
                    pending.extend(fields.iter().rev().map(|(_, ty)| ty));
                }
            }
        }
        Ok(())
    }

    /// Whether a type contains an execution reference, including nested aggregates.
    pub fn contains_reference(&self) -> bool {
        let mut pending = vec![self];
        while let Some(t) = pending.pop() {
            match t {
                Self::Reference(_) => return true,
                Self::Tuple(ts) => pending.extend(ts.iter()),
                Self::Array(_, t) | Self::Slice(t) | Self::Optional(t) => pending.push(t),
                Self::Map(k, v) => {
                    pending.push(k);
                    pending.push(v);
                }
                Self::Struct(_, fields) => pending.extend(fields.iter().map(|(_, t)| t)),
                _ => {}
            }
        }
        false
    }

    /// Estimates logical bytes required for a zero value without allocating it.
    /// Returns a saturating byte count; callers must validate the type first.
    #[cfg(feature = "runtime")]
    pub(crate) fn zero_logical_size(&self) -> usize {
        let mut total = 0usize;
        let mut pending = vec![(self, 1usize)];
        while let Some((ty, multiple)) = pending.pop() {
            total = total.saturating_add(64usize.saturating_mul(multiple));
            match ty {
                Type::Float(w) => total = total.saturating_add(w.bytes().saturating_mul(multiple)),
                Type::Array(len, element) => pending.push((
                    element,
                    multiple.saturating_mul(crate::limits::position(*len)),
                )),
                Type::Tuple(items) => pending.extend(items.iter().map(|t| (t, multiple))),
                Type::Struct(_, fields) => {
                    pending.extend(fields.iter().map(|(_, t)| (t, multiple)))
                }
                _ => {}
            }
        }
        total
    }

    /// Returns the element `Type` of an array or slice.
    ///
    /// # Errors
    ///
    /// Returns an error for any other type.
    pub fn element(&self) -> Result<Type> {
        match self {
            Self::Array(_, t) | Self::Slice(t) => Ok((**t).clone()),
            _ => Err("expected array or slice".into()),
        }
    }

    /// Retrieves the type of a tuple member or struct field by position.
    ///
    /// `index` (`u64`) is the zero-based member index. Returns its cloned `Type`.
    ///
    /// # Errors
    ///
    /// Rejects out-of-range indices and non-tuple/non-struct types.
    pub fn field(&self, index: u64) -> Result<Type> {
        match self {
            Self::Tuple(ts) => ts
                .get(crate::limits::position(index))
                .cloned()
                .ok_or("tuple index".into()),
            Self::Struct(_, f) => f
                .get(crate::limits::position(index))
                .map(|(_, t)| t.clone())
                .ok_or("field index".into()),
            _ => Err("expected struct".into()),
        }
    }
}
/// Opaque live handle. The owner token is not an allocation pointer; keeping it
/// alive prevents VM identity reuse while any old handle exists.
#[derive(Clone)]
pub struct LiveReference {
    owner: Arc<()>,
    allocation: u64,
    ty: ReferenceType,
}
impl std::fmt::Debug for LiveReference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveReference")
            .field("ty", &self.ty)
            .finish_non_exhaustive()
    }
}
impl PartialEq for LiveReference {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
            && self.allocation == other.allocation
            && self.ty == other.ty
    }
}
impl Eq for LiveReference {}

#[cfg(feature = "runtime")]
pub(crate) mod references;

/// Immutable typed runtime values; aggregate payloads use shared ownership.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// Signed integer payload.
    Int(i64),
    /// Unsigned byte payload.
    Byte(u8),
    /// Canonical floating-point bit representation.
    Float64(u64),
    Float(FloatWidth, Arc<[u8]>),
    /// Boolean payload.
    Bool(bool),
    /// Shared immutable UTF-8 text.
    String(Arc<str>),
    /// Error message, or `None` for the nil error.
    Error(Option<Arc<str>>),
    /// Tuple descriptor and ordered member values.
    Tuple(Type, Arc<[Value]>),
    /// Array or slice descriptor and shared element values.
    Sequence(Type, Arc<Vec<Value>>),
    /// Struct descriptor and immutable aligned ABI storage.
    Record(Type, Arc<crate::native_abi::RecordStorage>),
    /// Map descriptor and canonically ordered key/value pairs.
    Map(Type, Arc<Vec<(Value, Value)>>),
    /// Optional descriptor and shared payload when present.
    Optional(Type, Option<Arc<Value>>),
    /// Typed null reference.
    NullReference(ReferenceType),
    /// Opaque live reference; its target is owned by the VM.
    LiveReference(LiveReference),
    /// A declared member of a nominal enum.
    Enum(Type, i64),
}
impl Value {
    /// Constructs an enum value only if its number is a declared member.
    pub fn enum_value(ty: Type, number: i64) -> Result<Self> {
        let value = Self::Enum(ty, number);
        value.validate()?;
        Ok(value)
    }

    /// Constructs a canonical float64 `Value` from `n` (`f64`).
    /// Both signed zero representations become positive zero.
    ///
    /// # Errors
    ///
    /// Rejects NaN and infinite input.
    pub fn float(n: f64) -> Result<Self> {
        if !n.is_finite() {
            return Err("non-finite float".into());
        }
        Ok(Self::Float64(if n == 0.0 { 0 } else { n.to_bits() }))
    }

    /// Constructs an immutable string `Value` from `s` (`&str`).
    ///
    /// # Errors
    ///
    /// Rejects text that the memory budget of the running library function does not cover.
    pub fn text(s: &str) -> Result<Self> {
        crate::limits::admit(s.len(), 1)?;
        Ok(Self::String(s.into()))
    }

    /// Estimates the logical memory cost (`usize`) of this value.
    /// Includes a fixed per-node charge plus recursively counted content,
    /// regardless of physical sharing. Saturates instead of wrapping on overflow.
    #[doc(hidden)]
    #[inline]
    pub fn logical_size(&self) -> usize {
        match self {
            Self::Int(_) | Self::Byte(_) | Self::Float64(_) | Self::Bool(_) => 64,
            _ => self.nested_logical_size(),
        }
    }

    fn nested_logical_size(&self) -> usize {
        let mut total = 0usize;
        // The VM measures before every instruction under a memory budget:
        // a value without members is measured without allocating.
        let mut next = Some(self);
        let mut pending = Vec::new();
        while let Some(value) = next.take().or_else(|| pending.pop()) {
            total = total.saturating_add(64);
            match value {
                Self::String(s) | Self::Error(Some(s)) => total = total.saturating_add(s.len()),
                Self::Float(_, bytes) => total = total.saturating_add(bytes.len()),
                // The VM measures before every instruction under a memory
                // budget, so large arrays of numbers must not be walked.
                Self::Sequence(Type::Array(_, element) | Type::Slice(element), items)
                    if flat_size(element).is_some() =>
                {
                    let each = flat_size(element).unwrap_or_default();
                    total = total.saturating_add(each.saturating_mul(items.len()));
                }
                Self::Sequence(_, items) => pending.extend(items.iter()),
                Self::Tuple(_, items) => pending.extend(items.iter()),
                Self::Record(_, storage) => {
                    // Preserve the per-node charge (including null/live reference
                    // parity), but never charge less than the inline allocation.
                    // The pending handle values will supply their own node cost.
                    let handle_nodes = 64usize.saturating_mul(storage.handles().len());
                    let inline = storage
                        .inline_cost()
                        .saturating_add(handle_nodes)
                        .max(storage.allocated_bytes().saturating_add(64));
                    total = total
                        .saturating_add(inline.saturating_sub(64).saturating_sub(handle_nodes));
                    pending.extend(storage.handles());
                }
                Self::Map(Type::Map(key, value), items)
                    if flat_size(key).is_some() && flat_size(value).is_some() =>
                {
                    let each =
                        flat_size(key).unwrap_or_default() + flat_size(value).unwrap_or_default();
                    total = total.saturating_add(each.saturating_mul(items.len()));
                }
                Self::Map(_, items) => {
                    for (key, value) in items.iter() {
                        pending.push(key);
                        pending.push(value);
                    }
                }
                Self::Optional(_, Some(value)) => pending.push(value),
                _ => {}
            }
        }
        total
    }

    /// Returns the runtime `Type` of this value, cloning stored aggregate types.
    pub fn ty(&self) -> Type {
        match self {
            Self::Int(_) => Type::Int,
            Self::Byte(_) => Type::Byte,
            Self::Float64(_) => Type::Float64,
            Self::Float(w, _) => Type::Float(*w),
            Self::Bool(_) => Type::Bool,
            Self::String(_) => Type::String,
            Self::Error(_) => Type::Error,
            Self::Enum(t, _) => t.clone(),
            Self::NullReference(t) => Type::Reference(t.clone()),
            Self::LiveReference(r) => Type::Reference(r.ty.clone()),
            Self::Tuple(t, _)
            | Self::Sequence(t, _)
            | Self::Record(t, _)
            | Self::Map(t, _)
            | Self::Optional(t, _) => t.clone(),
        }
    }

    /** Whether [`Self::ty`] would return `ty`, without building that type. */
    fn has_type(&self, ty: &Type) -> bool {
        match (self, ty) {
            (Self::Int(_), Type::Int)
            | (Self::Byte(_), Type::Byte)
            | (Self::Float64(_), Type::Float64)
            | (Self::Bool(_), Type::Bool)
            | (Self::String(_), Type::String)
            | (Self::Error(_), Type::Error) => true,
            (Self::Float(width, _), Type::Float(expected)) => width == expected,
            (Self::NullReference(own), Type::Reference(expected)) => own == expected,
            (Self::LiveReference(own), Type::Reference(expected)) => own.ty == *expected,
            (
                Self::Enum(own, _)
                | Self::Tuple(own, _)
                | Self::Sequence(own, _)
                | Self::Record(own, _)
                | Self::Map(own, _)
                | Self::Optional(own, _),
                expected,
            ) => own == expected,
            _ => false,
        }
    }

    /// Constructs zero values bottom-up without recursion on the Rust call stack.
    /// Types are validated by the caller before this operation.
    pub fn zero(t: Type) -> Self {
        Self::try_zero(t).expect("zero value allocation")
    }

    /// Fallible zero construction for VM and compiler allocation boundaries.
    #[doc(hidden)]
    pub fn try_zero(t: Type) -> Result<Self> {
        let mut remaining = usize::MAX;
        Self::try_zero_with_storage_budget(t, &mut remaining)
    }

    // Reserve the new physical record allocations against the caller's
    // existing budget before materializing even absent optional payloads.
    pub(crate) fn try_zero_with_storage_budget(t: Type, remaining: &mut usize) -> Result<Self> {
        enum Finish {
            Tuple,
            Array(u64),
            Struct,
        }
        enum Step {
            Visit(Type),
            Complete(Type, usize, Finish),
        }
        let mut steps = vec![Step::Visit(t)];
        let mut built = Vec::<Value>::new();
        while let Some(step) = steps.pop() {
            match step {
                Step::Visit(ty) => match &ty {
                    Type::Int => built.push(Self::Int(0)),
                    Type::Byte => built.push(Self::Byte(0)),
                    Type::Float64 => built.push(Self::Float64(0)),
                    Type::Float(w) => built.push(Self::Float(*w, vec![0; w.bytes()].into())),
                    Type::Bool => built.push(Self::Bool(false)),
                    Type::String => built.push(Self::String("".into())),
                    Type::Error => built.push(Self::Error(None)),
                    Type::Enum(_, _, members) => built.push(Self::Enum(ty.clone(), members[0].1)),
                    Type::Reference(t) => built.push(Self::NullReference(t.clone())),
                    Type::Tuple(types) => {
                        let children = types.iter().cloned().collect::<Vec<_>>();
                        steps.push(Step::Complete(ty, children.len(), Finish::Tuple));
                        steps.extend(children.into_iter().rev().map(Step::Visit));
                    }
                    Type::Struct(_, fields) => {
                        let children = fields.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>();
                        steps.push(Step::Complete(ty, children.len(), Finish::Struct));
                        steps.extend(children.into_iter().rev().map(Step::Visit));
                    }
                    Type::Array(len, element) => {
                        let count = *len;
                        let child = (**element).clone();
                        steps.push(Step::Complete(ty, 1, Finish::Array(count)));
                        steps.push(Step::Visit(child));
                    }
                    Type::Slice(_) => built.push(Self::Sequence(ty, Vec::new().into())),
                    Type::Map(..) => built.push(Self::Map(ty, Vec::new().into())),
                    Type::Optional(_) => built.push(Self::Optional(ty, None)),
                },
                Step::Complete(ty, count, finish) => {
                    let children = built.split_off(built.len() - count);
                    built.push(match finish {
                        Finish::Tuple => Self::Tuple(ty, children.into()),
                        Finish::Struct => {
                            Self::record_with_storage_budget(ty, children, remaining)?
                        }
                        Finish::Array(len) => {
                            let element = children.into_iter().next().expect("array zero element");
                            let len = crate::limits::position(len);
                            if len
                                .checked_mul(element.logical_size())
                                .is_none_or(|bytes| bytes > *remaining)
                            {
                                return Err("memory budget exceeded".into());
                            }
                            let mut items = crate::limits::room(len)?;
                            items.resize(len, element);
                            Self::Sequence(ty, items.into())
                        }
                    });
                }
            }
        }
        built.pop().ok_or_else(|| "missing zero value".into())
    }

    /// Validates the runtime representation using a heap-allocated worklist.
    /// A child is checked against its declared type before visiting its contents.
    pub fn validate(&self) -> Result<()> {
        self.validate_inner(false)
    }

    /// Validates a serializable literal, including nested aggregate members.
    /// Live handles are runtime-only; typed null remains serializable.
    pub(crate) fn validate_literal(&self) -> Result<()> {
        self.validate_inner(true)
    }

    /// Construct a typed record with its sole retained payload in ABI storage.
    pub fn record(ty: Type, fields: Vec<Value>) -> Result<Self> {
        Self::record_with_storage_budget(ty, fields, &mut { usize::MAX })
    }

    pub(crate) fn record_with_storage_budget(
        ty: Type,
        fields: Vec<Value>,
        remaining: &mut usize,
    ) -> Result<Self> {
        let storage = crate::native_abi::RecordStorage::from_fields(&ty, &fields, remaining)?;
        Ok(Self::Record(ty, Arc::new(storage)))
    }

    pub(crate) fn validate_record_fields(ty: &Type, items: &[Value]) -> Result<()> {
        ty.validate()?;
        let Type::Struct(_, fields) = ty else {
            return Err("invalid value representation".into());
        };
        if items.len() != fields.len() {
            return Err("struct size".into());
        }
        Self::validate_pending(
            items
                .iter()
                .zip(fields.iter())
                .rev()
                .map(|(item, (_, ty))| (item, Some(ty)))
                .collect(),
            false,
        )
    }

    fn validate_inner(&self, literal: bool) -> Result<()> {
        Self::validate_pending(vec![(self, None)], literal)
    }

    /**
     * Checks every value in `pending` and everything inside it. An expected
     * type belongs to a parent type that was validated as a whole, so a value
     * of that type is not walked a second time.
     */
    fn validate_pending<'a>(
        mut pending: Vec<(&'a Value, Option<&'a Type>)>,
        literal: bool,
    ) -> Result<()> {
        while let Some((value, expected)) = pending.pop() {
            if expected.is_some_and(|ty| !value.has_type(ty)) {
                return Err("aggregate member type mismatch".into());
            }
            let checked = expected.is_some();
            let check = |ty: &Type| if checked { Ok(()) } else { ty.validate() };
            match value {
                Value::Int(_) | Value::Byte(_) | Value::Bool(_) | Value::Error(None) => {}
                Value::Enum(ty, number) => {
                    check(ty)?;
                    if !matches!(ty, Type::Enum(_, _, members) if members.iter().any(|(_, n)| n == number))
                    {
                        return Err("undeclared enum value".into());
                    }
                }
                Value::NullReference(_) if checked => {}
                Value::NullReference(t) => Type::Reference(t.clone()).validate()?,
                Value::LiveReference(r) => {
                    if literal {
                        return Err("live execution reference is not serializable".into());
                    }
                    if !checked {
                        Type::Reference(r.ty.clone()).validate()?;
                    }
                }
                Value::Float(w, bytes) => crate::float::validate(*w, bytes)?,
                Value::Float64(bits) => {
                    if Value::float(f64::from_bits(*bits))? != *value {
                        return Err("noncanonical float".into());
                    }
                }
                Value::Error(Some(_)) | Value::String(_) => {}
                Value::Sequence(ty, items) => {
                    check(ty)?;
                    let element = match ty {
                        Type::Array(len, element)
                            if items.len() == crate::limits::position(*len) =>
                        {
                            element.as_ref()
                        }
                        Type::Slice(element) => element.as_ref(),
                        Type::Array(..) => return Err("array size".into()),
                        _ => return Err("invalid value representation".into()),
                    };
                    pending.extend(items.iter().rev().map(|item| (item, Some(element))));
                }
                Value::Tuple(ty, items) => {
                    check(ty)?;
                    let Type::Tuple(types) = ty else {
                        return Err("invalid value representation".into());
                    };
                    if items.len() != types.len() {
                        return Err("tuple size".into());
                    }
                    pending.extend(
                        items
                            .iter()
                            .zip(types.iter())
                            .rev()
                            .map(|(item, ty)| (item, Some(ty))),
                    );
                }
                Value::Record(ty, storage) => {
                    check(ty)?;
                    if storage.ty() != ty || !matches!(ty, Type::Struct(..)) {
                        return Err("invalid value representation".into());
                    }
                    // Inline nodes were validated at construction. Continue
                    // through every handle for shared byte limits and literal rules.
                    pending.extend(storage.handles().iter().rev().map(|item| (item, None)));
                }
                Value::Map(ty, items) => {
                    check(ty)?;
                    let Type::Map(key_ty, value_ty) = ty else {
                        return Err("invalid value representation".into());
                    };
                    for (i, (key, _)) in items.iter().enumerate().skip(1) {
                        if key_cmp(&items[i - 1].0, key) != Some(Ordering::Less) {
                            return Err("duplicate or unordered map key".into());
                        }
                    }
                    for (key, val) in items.iter().rev() {
                        pending.push((val, Some(value_ty)));
                        pending.push((key, Some(key_ty)));
                    }
                }
                Value::Optional(ty, item) => {
                    check(ty)?;
                    let Type::Optional(inner) = ty else {
                        return Err("invalid value representation".into());
                    };
                    if let Some(item) = item {
                        pending.push((item, Some(inner)));
                    }
                }
            }
        }
        Ok(())
    }

    /// Consumes this value and converts integers, bytes, floats, and booleans
    /// to string values. Returns other variants unchanged.
    pub fn to_text(self) -> Self {
        match self {
            Self::Int(n) => Self::String(n.to_string().into()),
            Self::Byte(n) => Self::String(n.to_string().into()),
            Self::Float64(n) => Self::String(f64::from_bits(n).to_string().into()),
            Self::Float(w, bytes) => Self::String(crate::float::text(w, &bytes).into()),
            Self::Bool(b) => Self::String(b.to_string().into()),
            s => s,
        }
    }

    /// Constructs and validates an aggregate `Value`.
    ///
    /// `t` (`Type`) describes the target aggregate; `values` (`Vec<Value>`)
    /// contains its members. Map entries are supplied as alternating key/value
    /// pairs and sorted into canonical order. Returns the constructed value.
    ///
    /// # Errors
    ///
    /// Rejects unsupported types, malformed pairs, member mismatches, invalid
    /// optional arity, duplicate keys, and other aggregate validation failures.
    pub fn make(t: Type, values: Vec<Value>) -> Result<Self> {
        let v = match &t {
            #[cfg(any(not(feature = "without-array"), not(feature = "without-slice")))]
            Type::Array(..) | Type::Slice(_) => Self::Sequence(t.clone(), values.into()),
            #[cfg(not(feature = "without-tuple"))]
            Type::Tuple(..) => Self::Tuple(t.clone(), values.into()),
            Type::Struct(..) => Self::record(t.clone(), values)?,
            #[cfg(not(feature = "without-map"))]
            Type::Map(k, v) => {
                if values.len() % 2 != 0 {
                    return Err("map pairs".into());
                }
                if values
                    .chunks_exact(2)
                    .any(|p| &p[0].ty() != k.as_ref() || &p[1].ty() != v.as_ref())
                {
                    return Err("map member type mismatch".into());
                }
                {
                    let mut entries = values
                        .chunks_exact(2)
                        .map(|p| (p[0].clone(), p[1].clone()))
                        .collect::<Vec<_>>();
                    entries.sort_by(|(a, _), (b, _)| key_cmp(a, b).unwrap_or(Ordering::Equal));
                    Self::Map(t.clone(), entries.into())
                }
            }
            #[cfg(not(feature = "without-optional"))]
            Type::Optional(_) => {
                if values.len() > 1 {
                    return Err("optional arity".into());
                }
                Self::Optional(t.clone(), values.into_iter().next().map(Arc::new))
            }
            _ => return Err("invalid aggregate constructor".into()),
        };
        v.validate()?;
        Ok(v)
    }

    /// Reads a collection member using `k` (`&Value`) as the index or key.
    /// Returns the sequence element or an optional map value (empty if absent).
    ///
    /// # Errors
    ///
    /// Rejects non-integer or out-of-range sequence indices and non-indexable
    /// values. This method does not independently check the map key type.
    pub fn index(&self, k: &Value) -> Result<Value> {
        match self {
            #[cfg(any(not(feature = "without-array"), not(feature = "without-slice")))]
            Self::Sequence(_, a) => {
                let Self::Int(i) = k else {
                    return Err("expected integer index".into());
                };
                a.get(usize::try_from(*i).map_err(|_| "index out of range")?)
                    .cloned()
                    .ok_or("index out of range".into())
            }
            #[cfg(not(feature = "without-map"))]
            Self::Map(Type::Map(_, t), a) => Ok(Self::Optional(
                Type::Optional(t.clone()),
                find_key(a, k).ok().map(|i| Arc::new(a[i].1.clone())),
            )),
            _ => Err("not indexable".into()),
        }
    }

    /// Returns the number of sequence or map entries as an `i64`.
    ///
    /// # Errors
    ///
    /// Returns an error for values other than sequences or maps.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> Result<i64> {
        match self {
            #[cfg(any(not(feature = "without-array"), not(feature = "without-slice")))]
            Self::Sequence(_, a) => Ok(a.len() as i64),
            #[cfg(not(feature = "without-map"))]
            Self::Map(_, a) => Ok(a.len() as i64),
            _ => Err("not a collection".into()),
        }
    }

    /// Builds a new collection value with a replaced or inserted member.
    ///
    /// `k` (`Value`) is a sequence index or map key; `v` (`Value`) is the new
    /// member. Returns a validated `Value`, leaving the original unchanged.
    ///
    /// # Errors
    ///
    /// Rejects invalid indices, incompatible map member types, non-indexable
    /// values, and any validation failure in the resulting collection.
    pub fn replace(&self, k: Value, v: Value) -> Result<Self> {
        v.validate()?;
        self.clone().set(k, v)
    }

    /// Sets the member at index or key `k` to `v`, or inserts the key into a
    /// map. Returns the changed collection: it is changed in place when no
    /// other value shares its members, and copied otherwise, so a value that
    /// shares them never sees the change. `v` must be a valid value; only its
    /// type is checked.
    ///
    /// # Errors
    ///
    /// Rejects invalid indices, member types that do not match the collection
    /// and values that are not indexable.
    #[cfg_attr(
        all(
            feature = "without-array",
            feature = "without-slice",
            feature = "without-map"
        ),
        allow(unused_variables)
    )]
    pub fn set(self, k: Value, v: Value) -> Result<Self> {
        match self {
            #[cfg(any(not(feature = "without-array"), not(feature = "without-slice")))]
            Self::Sequence(t, mut a) => {
                let (Type::Array(_, element) | Type::Slice(element)) = &t else {
                    return Err("invalid value representation".into());
                };
                if !v.has_type(element) {
                    return Err("aggregate member type mismatch".into());
                }
                let Self::Int(i) = k else {
                    return Err("expected integer index".into());
                };
                let i = usize::try_from(i).map_err(|_| "index out of range")?;
                if i >= a.len() {
                    return Err("index out of range".into());
                }
                Arc::make_mut(&mut a)[i] = v;
                Ok(Self::Sequence(t, a))
            }
            #[cfg(not(feature = "without-map"))]
            Self::Map(t, mut a) => {
                let Type::Map(key, val) = &t else {
                    return Err("invalid value representation".into());
                };
                if !k.has_type(key) || !v.has_type(val) {
                    return Err("map member type mismatch".into());
                }
                match find_key(&a, &k) {
                    Ok(i) => Arc::make_mut(&mut a)[i].1 = v,
                    Err(i) => {
                        let members = Arc::make_mut(&mut a);
                        members
                            .try_reserve(1)
                            .map_err(|_| "map allocation failed")?;
                        members.insert(i, (k, v));
                    }
                }
                Ok(Self::Map(t, a))
            }
            _ => Err("not indexable".into()),
        }
    }

    /// Takes the member at index `k` out of an array or slice and returns the
    /// collection and the member. The collection is copied first when another
    /// value shares its members. A stand-in value holds the member's place
    /// until `set` puts a member back.
    ///
    /// # Errors
    ///
    /// Rejects values that are not arrays or slices and invalid indices.
    #[cfg(any(not(feature = "without-array"), not(feature = "without-slice")))]
    pub(crate) fn take(self, k: &Value) -> Result<(Self, Self)> {
        let Self::Sequence(t, mut a) = self else {
            return Err("expected array or slice".into());
        };
        let Self::Int(i) = k else {
            return Err("expected integer index".into());
        };
        let i = usize::try_from(*i).map_err(|_| "index out of range")?;
        if i >= a.len() {
            return Err("index out of range".into());
        }
        let member = std::mem::replace(&mut Arc::make_mut(&mut a)[i], Self::Bool(false));
        Ok((Self::Sequence(t, a), member))
    }

    /// Adds `v` to the end of a slice and returns it. The slice grows in
    /// place when no other value shares its members, with room for later
    /// members, and is copied otherwise. `v` must be a valid value; only its
    /// type is checked.
    ///
    /// # Errors
    ///
    /// Rejects values that are not slices, a member of another type and a
    /// failed allocation.
    pub fn push(self, v: Value) -> Result<Self> {
        let Self::Sequence(t @ Type::Slice(_), mut a) = self else {
            return Err("expected slice".into());
        };
        let Type::Slice(element) = &t else {
            return Err("expected slice".into());
        };
        if !v.has_type(element) {
            return Err("aggregate member type mismatch".into());
        }
        let members = Arc::make_mut(&mut a);
        members
            .try_reserve(1)
            .map_err(|_| "slice allocation failed")?;
        members.push(v);
        Ok(Self::Sequence(t, a))
    }
}

/// Finds key `k` in the ordered members `a` of a map. Returns `Ok` with its
/// position, or `Err` with the position where it belongs. A key of another
/// type is never found.
#[cfg(not(feature = "without-map"))]
fn find_key(a: &[(Value, Value)], k: &Value) -> std::result::Result<usize, usize> {
    if a.first()
        .is_some_and(|(first, _)| key_cmp(first, k).is_none())
    {
        return Err(a.len());
    }
    a.binary_search_by(|(key, _)| key_cmp(key, k).unwrap_or(Ordering::Less))
}

/// Compares `a` and `b` (`&Value`) as canonical map keys.
/// Returns `Some(Ordering)` for matching supported key types or `None`
/// for incomparable values.
fn key_cmp(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
        (Value::Byte(a), Value::Byte(b)) => Some(a.cmp(b)),
        (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
        (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

#[cfg(test)]
mod logical_size_tests {
    use super::*;

    /// Arrays and maps of fixed-size values are counted without visiting them,
    /// with the same result as visiting each one.
    #[test]
    fn flat_containers_count_like_their_elements() {
        let elements = [
            Value::Int(-7),
            Value::Byte(9),
            Value::Bool(true),
            Value::float(1.5).unwrap(),
        ];
        for element in elements {
            let ty = element.ty();
            let slice = Value::make(
                Type::Slice(Arc::new(ty.clone())),
                vec![element.clone(); 100],
            )
            .unwrap();
            assert_eq!(slice.logical_size(), 64 + 100 * element.logical_size());
            let map = Value::make(
                Type::Map(Arc::new(Type::Int), Arc::new(ty)),
                vec![
                    Value::Int(1),
                    element.clone(),
                    Value::Int(2),
                    element.clone(),
                ],
            )
            .unwrap();
            let pair = Value::Int(1).logical_size() + element.logical_size();
            assert_eq!(map.logical_size(), 64 + 2 * pair);
        }
    }
}
