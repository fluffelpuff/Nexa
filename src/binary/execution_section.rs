//! NXBF .exec payload: execution metadata and resource file references.
//! File contents belong to .files; foreign bindings and descriptor imports
//! remain in their respective sections.
use super::*;

/// Append .exec to the shared writer after taking the preceding payload.
/// Keep its module-wide symbol, type and signature tables for later sections.
pub(super) fn write(
    w: &mut Writer,
    execution: &ExecutionDescriptors,
    files: &mut Vec<resource_section::OwnedFile>,
) -> Result<()> {
    if !w.1.as_ref().is_some_and(|tables| tables.variable_counts) {
        return Err("NXBF execution requires shared NXBF tables".into());
    }
    encode_execution_fields(w, execution)?;
    resource_section::write(w, execution, files)
}

/// Decode a bounded .exec payload using the tables from .link. Carry forward
/// the remaining table expansion budget rather than resetting it per section.
/// The result contains only execution declarations, not a verified module.
pub(super) fn decode<'a>(
    payload: &'a [u8],
    link: &mut Reader<'a>,
    files: &[file_section::FileEntry<'_>],
) -> Result<ExecutionDescriptors> {
    if !link
        .tables
        .as_ref()
        .is_some_and(|tables| tables.variable_counts)
    {
        return Err("NXBF execution requires shared NXBF tables".into());
    }
    let mut section = Reader::raw(payload);
    section.tables = link.tables.clone();
    section.expanded = link.expanded;
    let mut execution = decode_execution_fields(&mut section)?;
    resource_section::read(&mut section, &mut execution, files)?;
    if section.pos != payload.len() {
        return Err("trailing execution section bytes".into());
    }
    link.expanded = section.expanded;
    link.tables = section.tables;
    Ok(execution)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata() -> ExecutionDescriptors {
        let entry = Id::symbol("function", "Work");
        let member = ContextMember {
            target: entry,
            visibility: Visibility::Public,
        };
        let owner = Type::Struct("Record".into(), vec![("value".into(), Type::Int)].into());
        ExecutionDescriptors {
            contexts: vec![ContextDescriptor {
                id: Id::symbol("context", "Data"),
                name: "Data".into(),
                version: SymbolVersion::INITIAL,
                slots: vec![ContextSlot {
                    name: "record".into(),
                    ty: owner.clone(),
                    read: Visibility::Public,
                    write: Visibility::Private,
                }],
                members: vec![member.clone()],
            }],
            vstacks: vec![VStackDescriptor {
                id: Id::symbol("vstack", "Task"),
                name: "Task".into(),
                version: SymbolVersion::INITIAL,
                entry,
                members: vec![member],
            }],
            events: vec![ModuleEvent {
                id: ModuleEvent::identity(None, "Changed"),
                name: "Changed".into(),
                source: None,
                exported: true,
                args: vec![owner.clone()],
                handlers: vec![entry],
            }],
            struct_events: vec![StructEvents {
                owner,
                events: vec![StructEvent {
                    name: "Changed".into(),
                    exported: true,
                    args: vec![Type::Int],
                }],
                specialization: Some(StructEventSpecialization {
                    template: "Record".into(),
                    args: vec![Type::Int],
                }),
            }],
            disabled_features: vec!["loop.for".into()],
            loop_regions: vec![LoopRegion {
                function: entry,
                entry: 256,
                end: 512,
                kind: LoopKind::Range,
            }],
            source_features: Some(crate::features::SOURCE_RESOURCES),
            ..ExecutionDescriptors::default()
        }
    }

    fn payload(execution: &ExecutionDescriptors) -> (Vec<u8>, Vec<u8>) {
        let mut w = Writer(Vec::new(), Some(WriteTables::new_nxbf()));
        write(&mut w, execution, &mut Vec::new()).unwrap();
        (w.0, w.1.unwrap().encode())
    }

    fn read<'a>(payload: &'a [u8], tables: &'a [u8]) -> Result<ExecutionDescriptors> {
        let mut link = Reader::raw(&[]);
        load_linking_tables(&mut link, tables)?;
        decode(payload, &mut link, &[])
    }

    #[test]
    fn execution_metadata_roundtrip_without_file_or_foreign_data() {
        let expected = metadata();
        let (original, original_tables) = payload(&expected);
        let mut with_files = expected.clone();
        with_files
            .foreign_bindings
            .push(crate::foreign::ForeignBinding {
                block: Id::symbol("foreign-block", "Script"),
                name: "Script".into(),
                namespace: "nexa_foreign/Script".into(),
                language: crate::foreign::ForeignLanguage::Python,
                entry: "main.py".into(),
                files: [("main.py".into(), b"print(1)".to_vec())]
                    .into_iter()
                    .collect(),
                functions: vec![],
                callbacks: vec![],
            });
        let (bytes, tables) = payload(&with_files);
        assert_eq!(bytes, original);
        assert_eq!(tables, original_tables);
        let mut link = Reader::raw(&[]);
        load_linking_tables(&mut link, &tables).unwrap();
        let budget = link.expanded;
        assert_eq!(decode(&bytes, &mut link, &[]).unwrap(), expected);
        assert!(link.expanded < budget);
    }

    #[test]
    fn execution_presence_and_bounds_are_explicit() {
        for source_features in [None, Some(0), Some(crate::features::SOURCE_ASSEMBLY)] {
            let execution = ExecutionDescriptors {
                source_features,
                ..ExecutionDescriptors::default()
            };
            let (bytes, tables) = payload(&execution);
            assert_eq!(read(&bytes, &tables).unwrap(), execution);
            for end in 0..bytes.len() {
                assert!(read(&bytes[..end], &tables).is_err());
            }
            let mut trailing = bytes.clone();
            trailing.push(0);
            assert!(read(&trailing, &tables).is_err());
        }
        let (mut bytes, tables) = payload(&ExecutionDescriptors::default());
        let mask_present = bytes.len() - 3;
        bytes[mask_present] = 2;
        assert!(read(&bytes, &tables).is_err());
        bytes[mask_present] = 1;
        bytes.insert(mask_present + 1, 0xff);
        assert!(read(&bytes, &tables).is_err());
    }

    #[test]
    fn execution_variable_counts_exceed_old_wire_width() {
        // Codec-only fixture, not a semantically verified handler list.
        let mut execution = metadata();
        execution.events[0].handlers = vec![Id::symbol("function", "Work"); u16::MAX as usize + 1];
        let (bytes, tables) = payload(&execution);
        assert_eq!(read(&bytes, &tables).unwrap(), execution);
    }
}
