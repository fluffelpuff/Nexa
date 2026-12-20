//! Session-local capabilities. Holding a handle does not allocate or root VM data.
use super::{WireAggregate, WireValue};
use crate::{Result, Type, Value};
use std::collections::BTreeMap;

#[derive(Clone)]
struct Grant {
    call: usize,
    value: Value,
}

#[derive(Clone)]
pub(super) struct Grants {
    next: usize,
    entries: BTreeMap<usize, Grant>,
}
impl Grants {
    pub(super) fn new() -> Self {
        Self {
            next: 1,
            entries: BTreeMap::new(),
        }
    }

    // Only the trusted host calls this, after checking the actual VM context.
    pub(super) fn export(&mut self, call: usize, value: &Value) -> Result<WireValue> {
        value.validate()?;
        let ty = match value.ty() {
            Type::Reference(ty) => ty,
            ty if ty.contains_reference() => {
                let aggregate =
                    WireAggregate::from_value(value, |leaf| match self.export(call, leaf)? {
                        WireValue::Reference { handle, .. } => Ok(handle),
                        _ => Err("invalid NBP reference leaf".into()),
                    })?;
                return Ok(WireValue::Aggregate(aggregate));
            }
            _ => return Ok(WireValue::Plain(value.clone())),
        };
        if matches!(value, Value::NullReference(_)) {
            return Ok(WireValue::Reference { ty, handle: None });
        }
        if !matches!(value, Value::LiveReference(_)) {
            return Err("invalid NBP reference".into());
        }
        let handle = self.next;
        self.next = handle
            .checked_add(1)
            .ok_or("NBP handle identity exhausted")?;
        self.entries.insert(
            handle,
            Grant {
                call,
                value: value.clone(),
            },
        );
        Ok(WireValue::Reference {
            ty,
            handle: Some(handle),
        })
    }

    #[cfg(test)]
    pub(super) fn import(&self, call: usize, wire: WireValue) -> Result<Value> {
        self.import_with_storage_budget(call, wire, &mut { usize::MAX })
    }

    pub(super) fn import_with_storage_budget(
        &self,
        call: usize,
        wire: WireValue,
        remaining: &mut usize,
    ) -> Result<Value> {
        match wire {
            WireValue::Plain(v) if !v.ty().contains_reference() => Ok(v),
            WireValue::Plain(_) => Err("unencoded NBP reference".into()),
            WireValue::Aggregate(v) => v.resolve_with_storage_budget(remaining, |ty, handle| {
                self.import_with_storage_budget(
                    call,
                    WireValue::Reference {
                        ty: ty.clone(),
                        handle,
                    },
                    &mut { usize::MAX },
                )
            }),
            WireValue::Reference { ty, handle: None } => Ok(Value::NullReference(ty)),
            WireValue::Reference {
                ty,
                handle: Some(handle),
            } => {
                let grant = self
                    .entries
                    .get(&handle)
                    .ok_or("unknown or released NBP handle")?;
                if grant.call != call || grant.value.ty() != Type::Reference(ty) {
                    return Err("NBP handle scope or type mismatch".into());
                }
                Ok(grant.value.clone())
            }
        }
    }
    pub(super) fn release(&mut self, handle: usize) -> Result<()> {
        self.entries
            .remove(&handle)
            .ok_or("unknown or released NBP handle")?;
        Ok(())
    }
    pub(super) fn end_call(&mut self, call: usize) {
        self.entries.retain(|_, g| g.call != call);
    }
    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{data::references::ReferenceArena, ReferenceType};

    #[test]
    fn live_handles_are_scoped_typed_and_never_reused() {
        let mut arena = ReferenceArena::default();
        let live = arena
            .allocate(ReferenceType::TcpConnection, vec![Value::Int(17)])
            .unwrap();
        let mut grants = Grants::new();
        let wire = grants.export(1, &live).unwrap();
        assert_eq!(
            wire,
            WireValue::Reference {
                ty: ReferenceType::TcpConnection,
                handle: Some(1)
            }
        );
        assert_eq!(grants.import(1, wire.clone()).unwrap(), live);
        assert!(grants.import(3, wire.clone()).is_err());
        assert!(grants
            .import(
                1,
                WireValue::Reference {
                    ty: ReferenceType::UdpSocket,
                    handle: Some(1)
                }
            )
            .is_err());
        assert!(Grants::new().import(1, wire.clone()).is_err());
        grants.release(1).unwrap();
        assert!(grants.release(1).is_err());
        assert!(grants.import(1, wire).is_err());
        let second = grants.export(1, &live).unwrap();
        assert_eq!(
            second,
            WireValue::Reference {
                ty: ReferenceType::TcpConnection,
                handle: Some(2)
            }
        );
        grants.end_call(1);
        assert!(grants.import(1, second).is_err());
    }

    #[test]
    fn bridge_handles_do_not_extend_vm_allocation_lifetime() {
        let mut arena = ReferenceArena::default();
        let live = arena
            .allocate(ReferenceType::TcpConnection, vec![Value::Int(17)])
            .unwrap();
        let mut grants = Grants::new();
        let wire = grants.export(1, &live).unwrap();
        assert!(arena.bridge_validate(&live, None).is_ok());
        assert_eq!(arena.collect(std::iter::empty::<&Value>()).unwrap(), 1);
        let borrowed = grants.import(1, wire).unwrap();
        assert!(arena.bridge_validate(&borrowed, None).is_err());
    }

    #[test]
    fn grants_exceed_old_count_limit_and_null_has_no_handle() {
        let mut arena = ReferenceArena::default();
        let live = arena
            .allocate(ReferenceType::TcpConnection, vec![Value::Int(17)])
            .unwrap();
        let mut grants = Grants::new();
        for _ in 0..300 {
            grants.export(1, &live).unwrap();
        }
        let null = Value::NullReference(ReferenceType::TcpConnection);
        let wire = grants.export(1, &null).unwrap();
        assert_eq!(
            wire,
            WireValue::Reference {
                ty: ReferenceType::TcpConnection,
                handle: None
            }
        );
        assert_eq!(grants.import(1, wire).unwrap(), null);
        grants.clear();
        assert_eq!(
            grants.export(3, &live).unwrap(),
            WireValue::Reference {
                ty: ReferenceType::TcpConnection,
                handle: Some(301)
            }
        );
    }
}

#[cfg(test)]
mod nested_tests {
    use super::*;
    use crate::{data::references::ReferenceArena, ReferenceType};

    #[test]
    fn reference_aggregate_import_charges_one_shared_storage_allowance() {
        let reference = ReferenceType::TcpConnection;
        let ty = Type::Struct(
            "BridgeBudget".into(),
            vec![("reference".into(), Type::Reference(reference.clone()))].into(),
        );
        let record = Value::record(ty.clone(), vec![Value::NullReference(reference)]).unwrap();
        let size = crate::native_abi::RecordStorage::allocation_size(&ty).unwrap();
        let mut grants = Grants::new();
        let wire = grants.export(1, &record).unwrap();
        let mut remaining = size - 1;
        assert!(grants
            .import_with_storage_budget(1, wire.clone(), &mut remaining)
            .is_err());
        let mut remaining = size;
        assert_eq!(
            grants
                .import_with_storage_budget(1, wire.clone(), &mut remaining)
                .unwrap(),
            record
        );
        assert_eq!(remaining, 0);
        assert!(grants
            .import_with_storage_budget(1, wire, &mut remaining)
            .is_err());
    }

    #[test]
    fn nested_handles_resolve_with_original_types_and_scope() {
        let mut arena = ReferenceArena::default();
        let live = arena
            .allocate(ReferenceType::TcpConnection, vec![Value::Int(17)])
            .unwrap();
        let r = live.ty();
        let null = Value::NullReference(ReferenceType::TcpConnection);
        let array_ty = Type::Array(2, r.clone().into());
        let array = Value::Sequence(array_ty, vec![live.clone(), null].into());
        let opt_ty = Type::Optional(array.ty().into());
        let opt = Value::Optional(opt_ty, Some(std::sync::Arc::new(array)));
        let map_ty = Type::Map(Type::Byte.into(), opt.ty().into());
        let map = Value::Map(map_ty, vec![(Value::Byte(1), opt)].into());
        let record_ty = Type::Struct("Nested".into(), vec![("data".into(), map.ty())].into());
        let record = Value::record(record_ty, vec![map]).unwrap();
        let tuple_ty = Type::Tuple(vec![record.ty(), Type::Int].into());
        let value = Value::Tuple(tuple_ty, vec![record, Value::Int(42)].into());
        assert!(arena.bridge_validate(&value, None).is_ok());
        let mut grants = Grants::new();
        let wire = grants.export(1, &value).unwrap();
        assert_eq!(grants.import(1, wire.clone()).unwrap(), value);
        assert!(grants.import(3, wire.clone()).is_err());
        grants.release(1).unwrap();
        assert!(grants.import(1, wire).is_err());
        let wire = grants.export(1, &value).unwrap();
        assert_eq!(arena.collect(std::iter::empty::<&Value>()).unwrap(), 1);
        assert!(arena
            .bridge_validate(&grants.import(1, wire.clone()).unwrap(), None)
            .is_err());
        grants.end_call(1);
        assert!(grants.import(1, wire).is_err());
    }

    #[test]
    fn nested_foreign_reference_and_wrong_handle_type_are_rejected() {
        let mut arena = ReferenceArena::default();
        let live = arena
            .allocate(ReferenceType::TcpConnection, vec![Value::Int(17)])
            .unwrap();
        let foreign = ReferenceArena::default()
            .allocate(ReferenceType::TcpConnection, vec![Value::Int(18)])
            .unwrap();
        let ty = Type::Slice(live.ty().into());
        let value = Value::Sequence(ty, vec![foreign].into());
        assert!(arena.bridge_validate(&value, None).is_err());
        let mut grants = Grants::new();
        grants.export(1, &live).unwrap();
        let wrong_ty = Type::Slice(Type::Reference(ReferenceType::UdpSocket).into());
        let wrong = WireAggregate::new(wrong_ty, vec![1, 0, 1, 0x0b, 1]).unwrap();
        assert!(grants.import(1, WireValue::Aggregate(wrong)).is_err());
    }
}
