//! Target-independent layout contract for Nexa's future native execution engines.
//! Guest layout is independent of Rust's in-memory enum representation.
//! No native entry point or unchecked address is exposed by this module.
// Parts of this module serve only the native backend, which Beta 1 does not compile.
#![cfg_attr(not(feature = "native-execution"), allow(dead_code))]
use crate::{EnumBase, Result, Signature, Type};

pub(crate) mod storage;
#[doc(hidden)]
pub use storage::Storage as RecordStorage;

/// Guest layout uses little-endian scalar bytes and alignment up to eight bytes.
/// Dynamic values and Nexa references occupy an opaque 64-bit handle slot.
/// Handles are not host pointers; resolving them requires VM ownership checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub size: usize,
    pub align: usize,
}

/// A field is addressed relative to the beginning of its containing value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldLayout {
    pub offset: usize,
    pub layout: Layout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    Scalar,
    Handle,
    Fields(Vec<FieldLayout>),
    Array {
        count: usize,
        element: Layout,
        stride: usize,
    },
    /// A one-byte presence tag at offset zero, followed by aligned payload.
    Optional {
        payload: FieldLayout,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeLayout {
    pub layout: Layout,
    pub shape: Shape,
}

/// Ordered argument slots and a separate, optional return-value area.
/// The function signature remains the authoritative type contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallLayout {
    pub inputs: TypeLayout,
    pub output: Option<TypeLayout>,
}

fn align_up(value: usize, align: usize) -> Result<usize> {
    // All alignments originate from the ABI's scalar layout rules.
    let mask = align - 1;
    Ok(crate::limits::add_size(value, mask)? & !mask)
}

fn scalar(size: usize) -> TypeLayout {
    TypeLayout {
        layout: Layout {
            size,
            align: size.min(8),
        },
        shape: Shape::Scalar,
    }
}

fn handle() -> TypeLayout {
    TypeLayout {
        layout: Layout { size: 8, align: 8 },
        shape: Shape::Handle,
    }
}

fn fields(items: impl IntoIterator<Item = Layout>) -> Result<TypeLayout> {
    let mut size = 0;
    let mut align = 1;
    let mut members = Vec::new();
    for layout in items {
        let offset = align_up(size, layout.align)?;
        size = crate::limits::add_size(offset, layout.size)?;
        align = align.max(layout.align);
        members.push(FieldLayout { offset, layout });
    }
    Ok(TypeLayout {
        layout: Layout {
            size: align_up(size, align)?,
            align,
        },
        shape: Shape::Fields(members),
    })
}

/// Derive layout from the shared Nexa type system. Aggregate traversal is
/// iterative; sizes and offsets are checked before being returned. No guest
/// storage is allocated and no independent depth/size limit is introduced.
/// Struct/tuple fields, fixed arrays and optional payloads are inline. Strings,
/// errors, slices, maps and references require VM-managed handle resolution.
pub fn type_layout(ty: &Type) -> Result<TypeLayout> {
    ty.validate()?;
    layout_of(ty)
}

/** [`type_layout`] for a type that is already known to be valid. */
pub(crate) fn layout_of(ty: &Type) -> Result<TypeLayout> {
    enum Step<'a> {
        Visit(&'a Type),
        Fields(usize),
        Array(usize),
        Optional,
    }
    let mut steps = vec![Step::Visit(ty)];
    let mut built = Vec::<TypeLayout>::new();
    while let Some(step) = steps.pop() {
        match step {
            Step::Visit(ty) => match ty {
                Type::Int | Type::Float64 => built.push(scalar(8)),
                Type::Byte | Type::Bool => built.push(scalar(1)),
                Type::Float(width) => built.push(scalar(width.bytes())),
                Type::Enum(_, base, _) => built.push(scalar(match base {
                    EnumBase::Int => 8,
                    EnumBase::Byte => 1,
                })),
                Type::String
                | Type::Error
                | Type::Slice(_)
                | Type::Map(..)
                | Type::Reference(_) => built.push(handle()),
                Type::Tuple(types) => {
                    steps.push(Step::Fields(types.len()));
                    steps.extend(types.iter().rev().map(Step::Visit));
                }
                Type::Struct(_, members) => {
                    steps.push(Step::Fields(members.len()));
                    steps.extend(members.iter().rev().map(|(_, ty)| Step::Visit(ty)));
                }
                Type::Array(count, element) => {
                    steps.push(Step::Array(
                        usize::try_from(*count).map_err(|_| "native array layout overflow")?,
                    ));
                    steps.push(Step::Visit(element.as_ref()));
                }
                Type::Optional(element) => {
                    steps.push(Step::Optional);
                    steps.push(Step::Visit(element.as_ref()));
                }
            },
            Step::Fields(count) => {
                let start = built
                    .len()
                    .checked_sub(count)
                    .ok_or("invalid layout traversal")?;
                let result = fields(built.drain(start..).map(|child| child.layout))?;
                built.push(result);
            }
            Step::Array(count) => {
                let element = built.pop().ok_or("invalid layout traversal")?.layout;
                let stride = align_up(element.size, element.align)?;
                let size = stride
                    .checked_mul(count)
                    .ok_or("native array layout overflow")?;
                built.push(TypeLayout {
                    layout: Layout {
                        size,
                        align: element.align,
                    },
                    shape: Shape::Array {
                        count,
                        element,
                        stride,
                    },
                });
            }
            Step::Optional => {
                let layout = built.pop().ok_or("invalid layout traversal")?.layout;
                let offset = align_up(1, layout.align)?;
                let size = align_up(crate::limits::add_size(offset, layout.size)?, layout.align)?;
                built.push(TypeLayout {
                    layout: Layout {
                        size,
                        align: layout.align,
                    },
                    shape: Shape::Optional {
                        payload: FieldLayout { offset, layout },
                    },
                });
            }
        }
    }
    if built.len() != 1 {
        return Err("invalid layout traversal".into());
    }
    built.pop().ok_or_else(|| "missing native layout".into())
}

/// Raw machine output has no handle table of its own. Only values whose
/// entire type tree is inline can be constructed from its bytes.
pub(crate) fn machine_inline_type(ty: &Type) -> bool {
    let mut pending = vec![ty];
    while let Some(ty) = pending.pop() {
        match ty {
            Type::Int
            | Type::Byte
            | Type::Bool
            | Type::Float64
            | Type::Float(_)
            | Type::Enum(..) => {}
            Type::Tuple(types) => pending.extend(types.iter()),
            Type::Struct(_, fields) => pending.extend(fields.iter().map(|(_, ty)| ty)),
            Type::Array(_, element) | Type::Optional(element) => pending.push(element.as_ref()),
            Type::String | Type::Error | Type::Slice(_) | Type::Map(..) | Type::Reference(_) => {
                return false
            }
        }
    }
    true
}

/// Both execution modes derive their input/output layouts from the exact same
/// signature. This is a layout calculation, not authorization to call a function.
pub fn call_layout(signature: &Signature) -> Result<CallLayout> {
    let mut args = Vec::new();
    for ty in &signature.args {
        args.push(type_layout(ty)?.layout);
    }
    Ok(CallLayout {
        inputs: fields(args)?,
        output: signature.result.as_ref().map(type_layout).transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FloatWidth, ReferenceType};
    use std::sync::Arc;

    #[test]
    fn struct_fields_use_shared_aligned_offsets() {
        let ty = Type::Struct(
            "Record".into(),
            vec![
                ("a".into(), Type::Byte),
                ("b".into(), Type::Int),
                ("c".into(), Type::Bool),
            ]
            .into(),
        );
        let result = type_layout(&ty).unwrap();
        assert_eq!(result.layout, Layout { size: 24, align: 8 });
        let Shape::Fields(members) = result.shape else {
            panic!("fields expected")
        };
        assert_eq!(
            members.iter().map(|f| f.offset).collect::<Vec<_>>(),
            vec![0, 8, 16]
        );
    }

    #[test]
    fn fixed_arrays_and_optionals_are_inline() {
        let ty = Type::Array(3, Arc::new(Type::Optional(Arc::new(Type::Int))));
        let result = type_layout(&ty).unwrap();
        assert_eq!(result.layout, Layout { size: 48, align: 8 });
        assert_eq!(
            result.shape,
            Shape::Array {
                count: 3,
                element: Layout { size: 16, align: 8 },
                stride: 16
            }
        );
        let optional = type_layout(&Type::Optional(Arc::new(Type::Int))).unwrap();
        assert_eq!(
            optional.shape,
            Shape::Optional {
                payload: FieldLayout {
                    offset: 8,
                    layout: Layout { size: 8, align: 8 }
                }
            }
        );
    }

    #[test]
    fn wide_scalars_and_opaque_handles_have_fixed_representation() {
        for width in FloatWidth::ALL {
            assert_eq!(
                type_layout(&Type::Float(width)).unwrap().layout.size,
                width.bytes()
            );
        }
        for ty in [
            Type::String,
            Type::Error,
            Type::Reference(ReferenceType::HostSubscription),
            Type::Slice(Arc::new(Type::Byte)),
            Type::Map(Arc::new(Type::String), Arc::new(Type::Int)),
        ] {
            assert_eq!(type_layout(&ty).unwrap(), handle());
        }
    }

    #[test]
    fn call_layout_uses_ordered_signature_and_separate_return_area() {
        let signature = Signature {
            args: vec![Type::Byte, Type::Int],
            result: Some(Type::Bool),
        };
        let call = call_layout(&signature).unwrap();
        assert_eq!(call.inputs.layout, Layout { size: 16, align: 8 });
        assert_eq!(call.output, Some(scalar(1)));
        let empty = call_layout(&Signature {
            args: vec![],
            result: None,
        })
        .unwrap();
        assert_eq!(empty.inputs.layout, Layout { size: 0, align: 1 });
        assert_eq!(empty.output, None);
    }

    #[test]
    fn overflow_and_invalid_types_are_rejected() {
        let mut ty = Type::Int;
        for _ in 0..8 {
            ty = Type::Array(u64::from(u16::MAX), Arc::new(ty));
        }
        assert!(type_layout(&ty).is_err());
        assert!(type_layout(&Type::Tuple(vec![Type::Int].into())).is_err());
    }
}
