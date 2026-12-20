//! Foreign binding metadata for native application and library bindings.
//! NXBF stores source files in the shared .files table.
use super::{file_section::FileEntry, nxbf, resource_section::OwnedFile, Reader, Writer};
use crate::{foreign::*, Result, MAX_PATH};
use std::collections::{BTreeMap, BTreeSet};

fn text(w: &mut Writer, value: &str) -> Result<()> {
    if value.len() > MAX_PATH {
        return Err("foreign path limit".into());
    }
    w.count(value.len())?;
    w.0.extend_from_slice(value.as_bytes());
    Ok(())
}
fn read_text(r: &mut Reader<'_>) -> Result<String> {
    let len = r.count(MAX_PATH)?;
    Ok(std::str::from_utf8(r.take(len)?)
        .map_err(|_| "foreign path UTF-8")?
        .to_owned())
}
fn contracts(w: &mut Writer, values: &[ForeignContract]) -> Result<()> {
    w.count(values.len())?;
    for c in values {
        w.id(c.id);
        w.name(&c.name)?;
        w.byte(c.asynchronous as u8);
        w.sig(&c.signature)?;
    }
    Ok(())
}
fn read_contracts(r: &mut Reader<'_>) -> Result<Vec<ForeignContract>> {
    let mut values = Vec::new();
    for _ in 0..r.count(MAX_CONTRACTS)? {
        r.charge_node()?;
        values.push(ForeignContract {
            id: r.id()?,
            name: r.name()?,
            asynchronous: r.boolean()?,
            signature: r.sig()?,
        });
    }
    Ok(values)
}
/// Collect each source and generated binding file in the common file table.
/// The binding payload contains only the corresponding file indices.
pub(super) fn write_references(
    w: &mut Writer,
    bindings: &[ForeignBinding],
    files: &mut Vec<OwnedFile>,
) -> Result<()> {
    if !w.1.as_ref().is_some_and(|tables| tables.variable_counts) {
        return Err("NXBF foreign bindings require shared NXBF tables".into());
    }
    write_bindings(w, bindings, files)
}

fn write_bindings(
    w: &mut Writer,
    bindings: &[ForeignBinding],
    file_table: &mut Vec<OwnedFile>,
) -> Result<()> {
    w.count(bindings.len())?;
    for b in bindings {
        w.id(b.block);
        w.name(&b.name)?;
        w.path(&b.namespace)?;
        w.byte(match b.language {
            ForeignLanguage::Python => 0,
            ForeignLanguage::NodeJs => 1,
            ForeignLanguage::Php => 2,
            ForeignLanguage::Java => 3,
        });
        text(w, &b.entry)?;
        w.count(b.files.len())?;
        for (path, data) in &b.files {
            if relative(path)? != *path {
                return Err("noncanonical foreign file path".into());
            }
            w.index(file_table.len());
            file_table.push((path.clone(), data.clone()));
        }
        contracts(w, &b.functions)?;
        contracts(w, &b.callbacks)?;
    }
    Ok(())
}
/// Resolve references back into the existing ForeignBinding representation.
/// Full module verification and runtime provisioning remain unchanged.
pub(super) fn read_references(
    r: &mut Reader<'_>,
    files: &[FileEntry<'_>],
) -> Result<Vec<ForeignBinding>> {
    if !r
        .tables
        .as_ref()
        .is_some_and(|tables| tables.variable_counts)
    {
        return Err("NXBF foreign bindings require shared NXBF tables".into());
    }
    read_bindings(r, files)
}

/// Produce the optional .foreign payload, keeping the module-wide tables
/// and file indices shared with the other sections. An empty binding list
/// does not produce a section. Preserve the preceding writer payload.
pub(super) fn encode_section(
    w: &mut Writer,
    bindings: &[ForeignBinding],
    files: &mut Vec<OwnedFile>,
) -> Result<Option<Vec<u8>>> {
    if bindings.is_empty() {
        return Ok(None);
    }
    let previous = std::mem::take(&mut w.0);
    let result = write_references(w, bindings, files);
    let payload = std::mem::replace(&mut w.0, previous);
    result?;
    Ok(Some(payload))
}

/// Resolve the named section after .link and .files have been decoded.
/// Absence means no foreign bindings. The bounded reader shares the remaining
/// expansion budget with the other sections, not a fresh per-section budget.
/// Semantic module verification still takes place before execution.
pub(super) fn decode_section<'a>(
    container: &nxbf::Container<'a>,
    link: &mut Reader<'a>,
    files: &[FileEntry<'_>],
) -> Result<Vec<ForeignBinding>> {
    let Some(foreign) = container.sections.get(nxbf::FOREIGN) else {
        return Ok(Vec::new());
    };
    if !container.sections.contains_key(nxbf::FILES) {
        return Err("missing NXBF .files section for .foreign".into());
    }
    let mut section = Reader::raw(foreign.payload);
    section.tables = link.tables.clone();
    section.expanded = link.expanded;
    let bindings = read_references(&mut section, files)?;
    if section.pos != foreign.payload.len() {
        return Err("trailing foreign section bytes".into());
    }
    link.expanded = section.expanded;
    Ok(bindings)
}

fn read_bindings(r: &mut Reader<'_>, file_table: &[FileEntry<'_>]) -> Result<Vec<ForeignBinding>> {
    let count = r.index()?;
    if count == 0 {
        return Err("empty foreign section".into());
    }
    let mut bindings = Vec::new();
    let mut total = 0usize;
    let mut referenced = BTreeSet::new();
    for _ in 0..count {
        r.charge_node()?;
        let block = r.id()?;
        let name = r.name()?;
        let namespace = r.path()?;
        let language = match r.byte()? {
            0 => ForeignLanguage::Python,
            1 => ForeignLanguage::NodeJs,
            2 => ForeignLanguage::Php,
            3 => ForeignLanguage::Java,
            _ => return Err("invalid foreign language".into()),
        };
        let entry = read_text(r)?;
        let mut files = BTreeMap::new();
        let mut size = 0usize;
        let file_count = r.index()?;
        for _ in 0..file_count {
            r.charge_node()?;
            let id = r.index()?;
            let file = file_table
                .get(id)
                .ok_or("invalid NXBF foreign file index")?;
            let path = relative(file.path)?;
            if path != file.path {
                return Err("noncanonical foreign file path".into());
            }
            if files
                .last_key_value()
                .is_some_and(|(previous, _)| previous >= &path)
            {
                return Err("unordered foreign files".into());
            }
            size = crate::limits::add_size(size, file.data.len())
                .map_err(|_| "foreign source size overflow")?;
            total = crate::limits::add_size(total, file.data.len())
                .map_err(|_| "foreign source size overflow")?;
            // Additional copies of a referenced file consume the existing
            // expansion budget, rather than permitting unbounded expansion.
            if !referenced.insert(id) {
                r.charge_expansion(crate::limits::add_size(file.path.len(), file.data.len())?)?;
            }
            files.insert(path, file.data.to_vec());
        }
        bindings.push(ForeignBinding {
            block,
            name,
            namespace,
            language,
            entry,
            files,
            functions: read_contracts(r)?,
            callbacks: read_contracts(r)?,
        });
    }
    Ok(bindings)
}

#[cfg(test)]
mod tests {
    use super::super::{
        execution_section, file_section, linking_section, load_linking_tables, tables::WriteTables,
    };
    use super::*;
    use crate::{Id, Signature, Type};

    fn binding(
        name: &str,
        language: ForeignLanguage,
        entry: &str,
        files: &[(&str, &[u8])],
    ) -> ForeignBinding {
        let namespace = namespace(None, name);
        let signature = Signature {
            args: vec![Type::Int],
            result: Some(Type::Int),
        };
        ForeignBinding {
            block: Id::symbol("foreign-block", &namespace),
            name: name.into(),
            functions: vec![ForeignContract {
                id: Id::symbol(&namespace, "Run"),
                name: "Run".into(),
                asynchronous: false,
                signature: signature.clone(),
            }],
            callbacks: vec![ForeignContract {
                id: Id::symbol("function", "Callback"),
                name: "Callback".into(),
                asynchronous: true,
                signature,
            }],
            namespace,
            language,
            entry: entry.into(),
            files: files
                .iter()
                .map(|(path, data)| ((*path).to_owned(), data.to_vec()))
                .collect(),
        }
    }

    fn encode_bindings(
        bindings: &[ForeignBinding],
        files: &mut Vec<OwnedFile>,
    ) -> (Vec<u8>, Vec<u8>) {
        let mut w = Writer(Vec::new(), Some(WriteTables::new_nxbf()));
        write_references(&mut w, bindings, files).unwrap();
        (w.0, w.1.unwrap().encode())
    }

    fn reader<'a>(payload: &'a [u8], tables: &'a [u8]) -> Reader<'a> {
        let mut r = Reader::raw(payload);
        load_linking_tables(&mut r, tables).unwrap();
        r
    }

    fn named_fixture(library: bool) -> (crate::Module, Vec<u8>) {
        use crate::{
            execution::ExecutionDescriptors, HostFunction, Language, LibraryVersion, Module,
        };
        let identity = library.then(|| "demo/library".to_owned());
        let mut b = binding(
            "Python",
            ForeignLanguage::Python,
            "main.py",
            &[("main.py", b"foreign source bytes")],
        );
        b.namespace = namespace(identity.as_deref(), &b.name);
        b.block = Id::symbol("foreign-block", &b.namespace);
        b.functions[0].id = Id::symbol(&b.namespace, &b.functions[0].name);
        let hosts = vec![HostFunction {
            id: b.functions[0].id,
            alias: b.namespace.clone(),
            name: b.functions[0].name.clone(),
            signature: b.functions[0].signature.clone(),
        }];
        let m = Module {
            language: Language::PlusPlus,
            library,
            identity,
            library_version: library.then_some(LibraryVersion {
                major: 1,
                minor: 0,
                patch: 0,
            }),
            dependency_versions: BTreeMap::new(),
            function_exports: vec![],
            type_exports: vec![],
            type_imports: vec![],
            dependencies: vec![],
            hosts,
            imports: vec![],
            states: vec![],
            functions: vec![],
            ui: None,
            execution: ExecutionDescriptors {
                filesystem_resources: [("Logo".into(), vec![0, 255])].into_iter().collect(),
                foreign_bindings: vec![b],
                ..ExecutionDescriptors::default()
            },
        };
        let mut w = linking_section::write(&m).unwrap();
        let metadata = std::mem::take(&mut w.0);
        let mut files = Vec::new();
        execution_section::write(&mut w, &m.execution, &mut files).unwrap();
        let foreign = encode_section(&mut w, &m.execution.foreign_bindings, &mut files)
            .unwrap()
            .unwrap();
        let exec = std::mem::take(&mut w.0);
        assert_eq!(files.len(), 2);
        assert!(!foreign
            .windows(20)
            .any(|bytes| bytes == b"foreign source bytes"));
        let views: Vec<_> = files
            .iter()
            .map(|(path, data)| FileEntry { path, data })
            .collect();
        let file_payload = file_section::encode(&views).unwrap();
        let link = linking_section::finish(metadata, w.1.take().unwrap()).unwrap();
        let bytes = nxbf::encode(
            nxbf::Header {
                library,
                has_ui: false,
            },
            &[
                nxbf::Section {
                    name: nxbf::FOREIGN,
                    required: true,
                    payload: &foreign,
                },
                nxbf::Section {
                    name: nxbf::FILES,
                    required: true,
                    payload: &file_payload,
                },
                nxbf::Section {
                    name: nxbf::EXEC,
                    required: true,
                    payload: &exec,
                },
                nxbf::Section {
                    name: nxbf::LINK,
                    required: true,
                    payload: &link,
                },
            ],
        )
        .unwrap();
        (m, bytes)
    }

    #[test]
    fn named_foreign_section_shares_link_and_files_for_applications_and_libraries() {
        // Codec-only fixtures: full function/callback verification is separate.
        for library in [false, true] {
            let (m, bytes) = named_fixture(library);
            let container = nxbf::decode(&bytes).unwrap();
            let (_, hosts, mut link) =
                linking_section::decode(container.sections[nxbf::LINK].payload, library).unwrap();
            assert_eq!(hosts, m.hosts);
            let files = file_section::decode(container.sections[nxbf::FILES].payload).unwrap();
            let mut execution = execution_section::decode(
                container.sections[nxbf::EXEC].payload,
                &mut link,
                &files,
            )
            .unwrap();
            assert!(execution.foreign_bindings.is_empty());
            let budget = link.expanded;
            execution.foreign_bindings = decode_section(&container, &mut link, &files).unwrap();
            assert_eq!(execution, m.execution);
            assert!(link.expanded < budget);
        }
    }

    #[test]
    fn named_foreign_section_is_optional_when_no_bindings_exist() {
        let mut w = Writer(vec![42], Some(WriteTables::new_nxbf()));
        let mut files = vec![("Logo".into(), vec![0, 255])];
        assert!(encode_section(&mut w, &[], &mut files).unwrap().is_none());
        assert_eq!(w.0, [42]);
        assert_eq!(files.len(), 1);
        let bytes = nxbf::encode(
            nxbf::Header {
                library: false,
                has_ui: false,
            },
            &[],
        )
        .unwrap();
        let container = nxbf::decode(&bytes).unwrap();
        let mut link = Reader::raw(&[]);
        assert!(decode_section(&container, &mut link, &[])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn named_foreign_section_checks_bounds_dependencies_and_remaining_budget() {
        let (_, bytes) = named_fixture(false);
        let mut trailing = Vec::new();
        let mut container = nxbf::decode(&bytes).unwrap();
        let foreign = container.sections[nxbf::FOREIGN];
        let file_section = container.sections[nxbf::FILES];
        let files = file_section::decode(file_section.payload).unwrap();
        let (_, _, mut link) =
            linking_section::decode(container.sections[nxbf::LINK].payload, false).unwrap();
        container.sections.remove(nxbf::FILES);
        assert!(decode_section(&container, &mut link, &files).is_err());
        container.sections.insert(nxbf::FILES, file_section);
        assert!(decode_section(&container, &mut link, &[]).is_err());
        for end in 0..foreign.payload.len() {
            container.sections.insert(
                nxbf::FOREIGN,
                nxbf::Section {
                    payload: &foreign.payload[..end],
                    ..foreign
                },
            );
            assert!(decode_section(&container, &mut link, &files).is_err());
        }
        // Extend the bounded payload with a byte; it must not be silently ignored.
        trailing.extend_from_slice(foreign.payload);
        trailing.push(0);
        container.sections.insert(
            nxbf::FOREIGN,
            nxbf::Section {
                payload: &trailing,
                ..foreign
            },
        );
        assert!(decode_section(&container, &mut link, &files).is_err());
        container.sections.insert(nxbf::FOREIGN, foreign);
        link.expanded = 0;
        assert!(decode_section(&container, &mut link, &files).is_err());
    }

    #[test]
    fn foreign_references_share_file_table_with_resources() {
        let bindings = vec![
            binding(
                "PythonOne",
                ForeignLanguage::Python,
                "main.py",
                &[
                    ("main.py", b"python first source"),
                    ("helpers.py", b"python helper source"),
                ],
            ),
            binding(
                "PythonTwo",
                ForeignLanguage::Python,
                "main.py",
                &[("main.py", b"python second source")],
            ),
            binding(
                "Node",
                ForeignLanguage::NodeJs,
                "__nexa_binding.cjs",
                &[
                    ("__nexa_binding.cjs", b"node generated binding"),
                    ("module.cjs", b"node source"),
                ],
            ),
            binding(
                "Php",
                ForeignLanguage::Php,
                "__nexa_binding.php",
                &[
                    ("__nexa_binding.php", b"php generated binding"),
                    ("module.php", b"php source"),
                ],
            ),
            binding(
                "Java",
                ForeignLanguage::Java,
                "demo.Engine",
                &[("demo/Engine.java", b"java source")],
            ),
        ];
        let mut files = vec![("Logo".into(), vec![0, 0xff])];
        let (payload, tables) = encode_bindings(&bindings, &mut files);
        assert_eq!(files.len(), 9);
        assert_eq!(files[0], ("Logo".to_owned(), vec![0, 0xff]));
        assert_eq!(files[2].0, "main.py");
        assert_eq!(files[3].0, "main.py");
        for (_, data) in &files[1..] {
            assert!(!payload
                .windows(data.len())
                .any(|bytes| bytes == data.as_slice()));
        }
        let views: Vec<_> = files
            .iter()
            .map(|(path, data)| FileEntry { path, data })
            .collect();
        let file_bytes = file_section::encode(&views).unwrap();
        let decoded_files = file_section::decode(&file_bytes).unwrap();
        let mut r = reader(&payload, &tables);
        assert_eq!(read_references(&mut r, &decoded_files).unwrap(), bindings);
        assert_eq!(r.pos, payload.len());
        assert!(read_references(&mut reader(&payload, &tables), &decoded_files[..8]).is_err());
    }

    #[test]
    fn foreign_references_reject_duplicate_paths_and_invalid_indices() {
        let bindings = [binding(
            "Python",
            ForeignLanguage::Python,
            "main.py",
            &[("helper.py", b"helper"), ("main.py", b"main")],
        )];
        let (payload, tables) = encode_bindings(&bindings, &mut Vec::new());
        let duplicate = [
            FileEntry {
                path: "main.py",
                data: b"one",
            },
            FileEntry {
                path: "main.py",
                data: b"two",
            },
        ];
        assert!(read_references(&mut reader(&payload, &tables), &duplicate).is_err());
        let invalid = [
            FileEntry {
                path: "../helper.py",
                data: b"one",
            },
            FileEntry {
                path: "main.py",
                data: b"two",
            },
        ];
        assert!(read_references(&mut reader(&payload, &tables), &invalid).is_err());
        assert!(read_references(&mut reader(&payload, &tables), &[]).is_err());
        let unordered = [
            FileEntry {
                path: "main.py",
                data: b"one",
            },
            FileEntry {
                path: "helper.py",
                data: b"two",
            },
        ];
        assert!(read_references(&mut reader(&payload, &tables), &unordered).is_err());
    }

    #[test]
    fn foreign_references_use_variable_indices_and_preserve_file_bytes() {
        let bytes = vec![0x42; 65_536];
        let bindings = [binding(
            "Python",
            ForeignLanguage::Python,
            "main.py",
            &[("main.py", &bytes)],
        )];
        let mut files = vec![("asset".into(), vec![]); 256];
        let (payload, tables) = encode_bindings(&bindings, &mut files);
        let mut r = reader(&payload, &tables);
        assert_eq!(r.index().unwrap(), 1);
        r.id().unwrap();
        r.name().unwrap();
        r.path().unwrap();
        r.byte().unwrap();
        read_text(&mut r).unwrap();
        assert_eq!(r.index().unwrap(), 1);
        assert_eq!(&payload[r.pos..r.pos + 3], &[0x22, 0, 1]);
        let views: Vec<_> = files
            .iter()
            .map(|(path, data)| FileEntry { path, data })
            .collect();
        assert_eq!(
            read_references(&mut reader(&payload, &tables), &views).unwrap(),
            bindings
        );
    }
}
