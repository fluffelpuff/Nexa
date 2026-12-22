//! NXBF .code payload: function declarations and their instruction streams.
//! Opcode semantics and the VM's internal operand types remain unchanged.
use super::*;

// Shared field layout, with structural counts selected by the writer.
pub(super) fn write_fields(w: &mut Writer, functions: &[Function]) -> Result<()> {
    w.count(functions.len())?;
    for f in functions {
        w.id(f.id);
        w.name(&f.name)?;
        w.byte(f.exported as u8);
        w.byte(f.asynchronous as u8);
        w.byte(f.owner.is_some() as u8);
        if let Some(id) = f.owner {
            w.id(id);
        }
        w.sig(&f.signature)?;
        w.types(&f.locals)?;
        w.count(f.code.len())?;
        for o in &f.code {
            w.op(o.clone())?;
        }
    }
    Ok(())
}

pub(super) fn read_fields(r: &mut Reader<'_>) -> Result<Vec<Function>> {
    let mut functions = Vec::new();
    for _ in 0..r.count(FORMAT_COUNT)? {
        let id = r.id()?;
        let name = r.name()?;
        let exported = r.boolean()?;
        let asynchronous = r.boolean()?;
        let owner = if r.boolean()? { Some(r.id()?) } else { None };
        let signature = r.sig()?;
        let locals = r.types()?;
        let n = r.count(FORMAT_COUNT)?;
        let mut code = Vec::new();
        for _ in 0..n {
            crate::limits::charge_load(std::mem::size_of::<crate::Op>())?;
            code.push(r.op()?);
        }
        functions.push(Function {
            id,
            name,
            exported,
            owner,
            asynchronous,
            signature,
            locals,
            code,
        });
    }
    Ok(functions)
}

/// Append .code using the module-wide tables collected by .link.
pub(super) fn write(w: &mut Writer, functions: &[Function]) -> Result<()> {
    if !w.1.as_ref().is_some_and(|tables| tables.variable_counts) {
        return Err("NXBF code requires shared NXBF tables".into());
    }
    for function in functions {
        if function.locals.len() > FORMAT_COUNT {
            return Err("invalid function shape".into());
        }
        for op in &function.code {
            if let Op::Const(value) = op {
                value.validate_literal()?;
            }
        }
    }
    write_fields(w, functions)
}

/// Decode one bounded payload and carry the shared expansion budget forward.
/// Full module verification is still required before executing the functions.
pub(super) fn decode<'a>(payload: &'a [u8], link: &mut Reader<'a>) -> Result<Vec<Function>> {
    if !link
        .tables
        .as_ref()
        .is_some_and(|tables| tables.variable_counts)
    {
        return Err("NXBF code requires shared NXBF tables".into());
    }
    let mut section = Reader::raw(payload);
    section.tables = link.tables.clone();
    section.expanded = link.expanded;
    let functions = read_fields(&mut section)?;
    if section.pos != payload.len() {
        return Err("trailing code section bytes".into());
    }
    link.expanded = section.expanded;
    Ok(functions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(name: &str, code: Vec<Op>) -> Function {
        Function {
            id: Id::symbol("function", name),
            name: name.into(),
            exported: false,
            asynchronous: false,
            owner: None,
            signature: Signature {
                args: vec![],
                result: None,
            },
            locals: vec![],
            code,
        }
    }

    fn payload(functions: &[Function]) -> (Vec<u8>, Vec<u8>) {
        let mut w = Writer::module(Vec::new());
        write(&mut w, functions).unwrap();
        (w.0, w.1.unwrap().encode())
    }

    fn read<'a>(bytes: &'a [u8], tables: &'a [u8]) -> Result<Vec<Function>> {
        let mut link = Reader::raw(&[]);
        load_linking_tables(&mut link, tables)?;
        decode(bytes, &mut link)
    }

    #[test]
    fn code_roundtrip_with_shared_tables_and_function_metadata() {
        let ty = Type::Struct("Record".into(), vec![("value".into(), Type::Int)].into());
        let target = function("Target", vec![Op::Return]);
        let mut caller = function(
            "Caller",
            vec![
                Op::Const(Value::Int(42)),
                Op::Make(ty.clone(), 1),
                Op::Call(target.id),
                Op::Return,
            ],
        );
        caller.signature = Signature {
            args: vec![ty.clone()],
            result: Some(ty.clone()),
        };
        caller.locals = vec![ty];
        caller.exported = true;
        caller.asynchronous = true;
        caller.owner = Some(Id::symbol("component", "Owner"));
        let functions = vec![caller, target];
        let (bytes, tables) = payload(&functions);
        let mut link = Reader::raw(&[]);
        load_linking_tables(&mut link, &tables).unwrap();
        let budget = link.expanded;
        assert_eq!(decode(&bytes, &mut link).unwrap(), functions);
        assert!(link.expanded < budget);
    }

    #[test]
    fn code_variable_counts_and_operands() {
        let mut f = function(
            "Work",
            vec![
                Op::LoadLocal(256),
                Op::StoreState(255),
                Op::JumpFalseBlock(256, 512),
                Op::Make(Type::Int, 256),
                Op::Feature(123, vec![7; 256]),
                Op::Return,
            ],
        );
        f.locals = vec![Type::Int; 257];
        f.code.extend(vec![Op::Return; 256]);
        let functions: Vec<_> = (0..256)
            .map(|i| {
                let mut item = f.clone();
                item.name = format!("Work{i}");
                item.id = Id::symbol("function", &item.name);
                item
            })
            .collect();
        let (bytes, tables) = payload(&functions);
        assert_eq!(&bytes[..3], &[0x22, 0, 1]);
        assert_eq!(read(&bytes, &tables).unwrap(), functions);
        let large = [function("Large", vec![Op::Feature(123, vec![7; 65_536])])];
        let (bytes, tables) = payload(&large);
        assert_eq!(read(&bytes, &tables).unwrap(), large);
        let mut w = Writer::module(Vec::new());
        w.op(Op::LoadLocal(256)).unwrap();
        w.op(Op::JumpFalseBlock(256, 512)).unwrap();
        assert_eq!(
            w.0,
            [1, 0x22, 0, 1, 20, 0x22, 255, 255, 0x22, 0, 1, 0x22, 0, 2]
        );
    }

    #[test]
    fn code_payload_rejects_truncation_trailing_and_unknown_opcodes() {
        let (bytes, tables) = payload(&[function("Work", vec![Op::Return])]);
        for end in 0..bytes.len() {
            assert!(read(&bytes[..end], &tables).is_err());
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(read(&trailing, &tables).is_err());
        let mut invalid = bytes;
        *invalid.last_mut().unwrap() = 255;
        assert!(read(&invalid, &tables).is_err());
        let (empty, tables) = payload(&[]);
        assert_eq!(empty, [0x0b, 0]);
        assert!(read(&empty, &tables).unwrap().is_empty());
    }

    #[test]
    fn code_keeps_indices_and_targets_beyond_16_bits() {
        let code = [65_534, 65_535, 65_536, u64::from(u32::MAX) + 1, 1 << 62]
            .into_iter()
            .flat_map(|n| {
                [
                    Op::LoadLocal(n),
                    Op::Jump(n),
                    Op::JumpFalse(n),
                    Op::JumpFalseBlock(n, n),
                ]
            })
            .collect();
        let functions = [function("Work", code)];
        let (bytes, tables) = payload(&functions);
        assert_eq!(read(&bytes, &tables).unwrap(), functions);
    }
}
