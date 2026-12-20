//! NXBF resource declarations in .exec. File contents live only in .files.
//! Literal references are decoded into ordinary typed Values before verification.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

// A zero tag is not a valid variable UInt length. Only string and byte-slice
// bodies in NXBF may use it instead of their ordinary length encoding.
pub(super) const FILE_VALUE: u8 = 0;
const VFS_ONLY: u8 = 0;
const TEXT: u8 = 1;
const BYTES: u8 = 2;

pub(super) type OwnedFile = (String, Vec<u8>);

fn byte_slice(ty: &Type) -> bool {
    matches!(ty, Type::Slice(element) if element.as_ref() == &Type::Byte)
}

fn length(value: &Value) -> Option<usize> {
    match value {
        Value::String(text) => Some(text.len()),
        Value::Sequence(ty, items) if byte_slice(ty) => Some(items.len()),
        _ => None,
    }
}

fn typed(kind: u8, data: &[u8]) -> Result<Option<Value>> {
    match kind {
        VFS_ONLY => Ok(None),
        TEXT => Ok(Some(Value::text(
            std::str::from_utf8(data).map_err(|_| "invalid embedded UTF-8")?,
        )?)),
        BYTES => {
            if data.len() > data::MAX_COLLECTION {
                return Err("embedded byte value limit".into());
            }
            Ok(Some(Value::make(
                Type::Slice(Arc::new(Type::Byte)),
                data.iter().copied().map(Value::Byte).collect(),
            )?))
        }
        _ => Err("invalid embedded resource kind".into()),
    }
}

// Keep declarations in source order, including equal names in local scopes.
// The VFS map is still keyed by alias; only its final matching declaration
// is exposed. A pre-existing VFS-only entry remains a separate mapping.
pub(super) fn write(
    w: &mut Writer,
    execution: &ExecutionDescriptors,
    files: &mut Vec<OwnedFile>,
) -> Result<()> {
    let mut exposed = BTreeMap::new();
    for (index, resource) in execution.embedded_resources.iter().enumerate() {
        if execution.filesystem_resources.get(&resource.name) == Some(&resource.data) {
            exposed.insert(resource.name.as_str(), index);
        }
    }
    let vfs_only = execution
        .filesystem_resources
        .keys()
        .filter(|name| !exposed.contains_key(name.as_str()))
        .count();
    w.index(crate::limits::add_size(
        execution.embedded_resources.len(),
        vfs_only,
    )?);
    for (index, resource) in execution.embedded_resources.iter().enumerate() {
        let kind = if resource.text { TEXT } else { BYTES };
        let value = typed(kind, &resource.data)?.ok_or("missing embedded resource value")?;
        let id = files.len();
        w.name(&resource.name)?;
        w.byte(kind);
        w.byte((exposed.get(resource.name.as_str()) == Some(&index)) as u8);
        w.index(id);
        files.push((resource.name.clone(), resource.data.clone()));
        let tables = w.1.as_mut().ok_or("NXBF resource tables unavailable")?;
        tables.charge(resource.data.len());
        tables.resource_values.push((id, value));
    }
    for (name, data) in &execution.filesystem_resources {
        if exposed.contains_key(name.as_str()) {
            continue;
        }
        let id = files.len();
        w.name(name)?;
        w.byte(VFS_ONLY);
        w.byte(1);
        w.index(id);
        files.push((name.clone(), data.clone()));
    }
    Ok(())
}

pub(super) fn read(
    r: &mut Reader<'_>,
    execution: &mut ExecutionDescriptors,
    files: &[file_section::FileEntry<'_>],
) -> Result<()> {
    let count = r.index()?;
    let mut values = BTreeMap::new();
    let mut seen_files = BTreeSet::new();
    for _ in 0..count {
        r.charge_node()?;
        let name = r.name()?;
        let kind = r.byte()?;
        let exposed = r.boolean()?;
        if kind == VFS_ONLY && !exposed {
            return Err("resource has no use".into());
        }
        let id = r.index()?;
        let file = files.get(id).ok_or("invalid NXBF resource file index")?;
        if !seen_files.insert(id) || file.path != name.as_str() {
            return Err("invalid NXBF resource file mapping".into());
        }
        if kind != VFS_ONLY {
            r.charge_expansion(file.data.len())?;
        }
        if let Some(value) = typed(kind, file.data)? {
            values.insert(id, value);
            execution
                .embedded_resources
                .push(crate::execution::EmbeddedResource {
                    name: name.clone(),
                    data: file.data.to_vec(),
                    text: kind == TEXT,
                });
        }
        if exposed {
            if file.data.len() > MAX_TEXT {
                return Err("filesystem resource value limit".into());
            }
            if execution
                .filesystem_resources
                .insert(name, file.data.to_vec())
                .is_some()
            {
                return Err("duplicate NXBF filesystem resource name".into());
            }
        }
    }
    let tables = r
        .tables
        .as_mut()
        .ok_or("NXBF resource tables unavailable")?;
    Arc::make_mut(tables).resource_values = values;
    Ok(())
}

pub(super) fn literal_reference(tables: &WriteTables, value: &Value) -> Option<(usize, usize)> {
    if !tables.variable_counts {
        return None;
    }
    let len = length(value)?;
    // The existing compiler expands resource constants into ordinary Values.
    // Compare only to declared resource values; never merge file entries.
    tables
        .resource_values
        .iter()
        .find(|(_, candidate)| candidate == value)
        .map(|(id, _)| (*id, len))
}

pub(super) fn read_literal(r: &mut Reader<'_>, ty: &Type) -> Result<Option<Value>> {
    if !r
        .tables
        .as_ref()
        .is_some_and(|tables| tables.variable_counts)
        || !(ty == &Type::String || byte_slice(ty))
        || r.bytes.get(r.pos) != Some(&FILE_VALUE)
    {
        return Ok(None);
    }
    r.byte()?;
    let id = r.index()?;
    let value = r
        .tables
        .as_ref()
        .and_then(|tables| tables.resource_values.get(&id))
        .ok_or("invalid NXBF resource value reference")?
        .clone();
    if value.ty() != *ty {
        return Err("NXBF resource reference type mismatch".into());
    }
    r.charge_expansion(length(&value).ok_or("invalid resource reference type")?)?;
    Ok(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::EmbeddedResource;

    #[test]
    fn resources_share_file_payload_and_preserve_visibility_and_types() {
        let text = Value::text("Grüße\r\n").unwrap();
        let bytes = Value::make(
            Type::Slice(Arc::new(Type::Byte)),
            vec![Value::Byte(0), Value::Byte(255)],
        )
        .unwrap();
        let mut execution = ExecutionDescriptors::default();
        execution.embedded_resources.push(EmbeddedResource {
            name: "Data".into(),
            data: vec![0, 255],
            text: false,
        });
        execution.embedded_resources.push(EmbeddedResource {
            name: "Text".into(),
            data: "Grüße\r\n".as_bytes().to_vec(),
            text: true,
        });
        execution
            .filesystem_resources
            .insert("Text".into(), "Grüße\r\n".as_bytes().to_vec());
        execution
            .filesystem_resources
            .insert("VfsOnly".into(), vec![42]);
        let mut w = Writer(Vec::new(), Some(WriteTables::new_nxbf()));
        let mut files = vec![("unrelated.py".into(), b"print(1)".to_vec())];
        execution_section::write(&mut w, &execution, &mut files).unwrap();
        let exec = std::mem::take(&mut w.0);
        w.val(&text).unwrap();
        w.val(&bytes).unwrap();
        let literal = std::mem::take(&mut w.0);
        assert_eq!(&literal[..4], &[3, FILE_VALUE, 0x0b, 2]);
        assert_eq!(files.len(), 4);
        let views: Vec<_> = files
            .iter()
            .map(|(path, data)| file_section::FileEntry { path, data })
            .collect();
        let payload = file_section::encode(&views).unwrap();
        let decoded_files = file_section::decode(&payload).unwrap();
        let tables = w.1.unwrap().encode();
        let mut link = Reader::raw(&[]);
        load_linking_tables(&mut link, &tables).unwrap();
        assert_eq!(
            execution_section::decode(&exec, &mut link, &decoded_files).unwrap(),
            execution
        );
        let mut r = Reader::raw(&literal);
        r.tables = link.tables.clone();
        r.expanded = link.expanded;
        assert_eq!(r.val().unwrap(), text);
        assert_eq!(r.val().unwrap(), bytes);
        assert_eq!(r.pos, literal.len());
        assert!(execution_section::decode(&exec, &mut link, &decoded_files[..1]).is_err());
        let mut wrong = Reader::raw(&[3, FILE_VALUE, 0x0b, 1]);
        wrong.tables = link.tables.clone();
        wrong.expanded = link.expanded;
        assert!(wrong.val().is_err()); // byte resource used as string
        let mut foreign = Reader::raw(&[3, FILE_VALUE, 0x0b, 0]);
        foreign.tables = link.tables.clone();
        foreign.expanded = link.expanded;
        assert!(foreign.val().is_err()); // unrelated file is not a resource literal
    }

    #[test]
    fn identical_resource_declarations_remain_separate_files() {
        let mut execution = ExecutionDescriptors::default();
        execution.embedded_resources.push(EmbeddedResource {
            name: "A".into(),
            data: b"same".to_vec(),
            text: true,
        });
        execution.embedded_resources.push(EmbeddedResource {
            name: "B".into(),
            data: b"same".to_vec(),
            text: true,
        });
        let mut files = Vec::new();
        let mut w = Writer(Vec::new(), Some(WriteTables::new_nxbf()));
        write(&mut w, &execution, &mut files).unwrap();
        assert_eq!(
            files,
            vec![
                ("A".to_owned(), b"same".to_vec()),
                ("B".to_owned(), b"same".to_vec())
            ]
        );
    }

    #[test]
    fn same_alias_in_different_scopes_and_state_code_references() {
        let mut execution = ExecutionDescriptors::default();
        let first = Value::text("first").unwrap();
        let second = Value::text("second").unwrap();
        execution.embedded_resources.push(EmbeddedResource {
            name: "Local".into(),
            data: b"first".to_vec(),
            text: true,
        });
        execution.embedded_resources.push(EmbeddedResource {
            name: "Local".into(),
            data: b"second".to_vec(),
            text: true,
        });
        execution
            .filesystem_resources
            .insert("Local".into(), b"second".to_vec());
        let states = vec![State {
            name: "Saved".into(),
            storage: Storage::State,
            initial: first.clone(),
        }];
        let functions = vec![Function {
            id: Id::symbol("function", "Work"),
            name: "Work".into(),
            exported: false,
            asynchronous: false,
            owner: None,
            signature: Signature {
                args: vec![],
                result: Some(Type::String),
            },
            locals: vec![],
            code: vec![Op::Const(second), Op::Return],
        }];
        let mut files = Vec::new();
        let mut w = Writer(Vec::new(), Some(WriteTables::new_nxbf()));
        execution_section::write(&mut w, &execution, &mut files).unwrap();
        let exec = std::mem::take(&mut w.0);
        state_section::write(&mut w, &states).unwrap();
        let state = std::mem::take(&mut w.0);
        code_section::write(&mut w, &functions).unwrap();
        let code = std::mem::take(&mut w.0);
        assert!(!state.windows(5).any(|bytes| bytes == b"first"));
        assert!(!code.windows(6).any(|bytes| bytes == b"second"));
        let tables = w.1.unwrap().encode();
        let mut link = Reader::raw(&[]);
        load_linking_tables(&mut link, &tables).unwrap();
        let views: Vec<_> = files
            .iter()
            .map(|(path, data)| file_section::FileEntry { path, data })
            .collect();
        assert_eq!(
            execution_section::decode(&exec, &mut link, &views).unwrap(),
            execution
        );
        assert_eq!(state_section::decode(&state, &mut link).unwrap(), states);
        assert_eq!(code_section::decode(&code, &mut link).unwrap(), functions);
    }
}
