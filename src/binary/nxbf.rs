//! NXBF container framing. Section payloads are interpreted separately.
//! Full module verification is required before execution.
use super::{uint, Reader, Result};
use crate::limits::add_size;
use std::collections::{BTreeMap, BTreeSet};

pub const MAGIC: &[u8; 4] = b"NXBF";
pub const HEADER_SIZE: usize = MAGIC.len() + 1;
pub const IS_DYNLIB: u8 = 0x01;
pub const HAS_UI: u8 = 0x02;
/// The VM translates the functions marked with `JitMark`.
pub const JIT: u8 = 0x04;
pub const REQUIRED: u8 = 0x01;

// Central registry of section names. Payload codecs will use these names.
pub const LINK: &str = ".link";
pub const EXEC: &str = ".exec";
pub const STATE: &str = ".state";
pub const CODE: &str = ".code";
pub const FOREIGN: &str = ".foreign";
pub const FILES: &str = ".files";
pub const UI: &str = ".ui";
pub const LIBS: &str = ".libs";
pub const KNOWN_SECTIONS: &[&str] = &[
    LINK,
    EXEC,
    STATE,
    CODE,
    FOREIGN,
    FILES,
    UI,
    LIBS,
    super::dynamic_section::SIZE,
    super::dynamic_section::DATA,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub library: bool,
    pub has_ui: bool,
    pub jit: bool,
}

impl Header {
    fn flags(self) -> u8 {
        (if self.library { IS_DYNLIB } else { 0 })
            | (if self.has_ui { HAS_UI } else { 0 })
            | (if self.jit { JIT } else { 0 })
    }

    fn profile(self) -> crate::Language {
        if self.has_ui {
            crate::Language::Sharp
        } else {
            crate::Language::PlusPlus
        }
    }

    fn read(r: &mut Reader<'_>) -> Result<Self> {
        if r.take(MAGIC.len())? != MAGIC.as_slice() {
            return Err("invalid NXBF magic".into());
        }
        let flags = r.byte()?;
        if flags & !(IS_DYNLIB | HAS_UI | JIT) != 0 {
            return Err("invalid NXBF header flags".into());
        }
        Ok(Self {
            library: flags & IS_DYNLIB != 0,
            has_ui: flags & HAS_UI != 0,
            jit: flags & JIT != 0,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section<'a> {
    pub name: &'a str,
    pub required: bool,
    pub payload: &'a [u8],
}

/// Validated framing and borrowed payloads of recognized sections. This is
/// not a verified executable module. Unknown optional sections are omitted.
#[derive(Debug, PartialEq, Eq)]
pub struct Container<'a> {
    pub header: Header,
    pub sections: BTreeMap<&'a str, Section<'a>>,
}

fn check_section<'a>(name: &'a str, required: bool, seen: &mut BTreeSet<&'a str>) -> Result<bool> {
    if name.is_empty() {
        return Err("empty NXBF section name".into());
    }
    if !seen.insert(name) {
        return Err("duplicate NXBF section name".into());
    }
    let known = KNOWN_SECTIONS.contains(&name);
    if required && !known {
        return Err(format!("unknown required NXBF section: {name}"));
    }
    Ok(known)
}

fn check_ui(header: Header, seen: &BTreeSet<&str>) -> Result<()> {
    if header.has_ui != seen.contains(UI) {
        return Err("NXBF UI flag does not match .ui section".into());
    }
    Ok(())
}

/// Encodes named sections in the supplied order, without fixed offsets,
/// section counts, language identifiers or a container version field.
pub fn encode(header: Header, sections: &[Section<'_>]) -> Result<Vec<u8>> {
    let mut seen = BTreeSet::new();
    let mut out = MAGIC.to_vec();
    out.push(header.flags());
    for section in sections {
        check_section(section.name, section.required, &mut seen)?;
        let mut name_len = Vec::new();
        uint::write_index(&mut name_len, section.name.len());
        let mut payload_len = Vec::new();
        uint::write_index(&mut payload_len, section.payload.len());
        let prefix = add_size(add_size(name_len.len(), section.name.len())?, 1)?;
        let len = add_size(add_size(prefix, payload_len.len())?, section.payload.len())?;
        out.try_reserve(len).map_err(|_| "NXBF allocation failed")?;
        out.extend_from_slice(&name_len);
        out.extend_from_slice(section.name.as_bytes());
        out.push(if section.required { REQUIRED } else { 0 });
        out.extend_from_slice(&payload_len);
        out.extend_from_slice(section.payload);
    }
    check_ui(header, &seen)?;
    Ok(out)
}

/// Scans the complete container, checking bounds and section identities.
/// Known payloads are left uninterpreted until their section codecs run.
pub fn decode(bytes: &[u8]) -> Result<Container<'_>> {
    crate::limits::charge_load(bytes.len())?;
    let mut r = Reader::raw(bytes);
    let header = Header::read(&mut r)?;
    let mut seen = BTreeSet::new();
    let mut sections = BTreeMap::new();
    while r.pos != bytes.len() {
        let name_len = uint::read_index(&mut r)?;
        let name = std::str::from_utf8(r.take(name_len)?)
            .map_err(|_| "invalid NXBF section name UTF-8")?;
        let flags = r.byte()?;
        if flags & !REQUIRED != 0 {
            return Err("invalid NXBF section flags".into());
        }
        let required = flags & REQUIRED != 0;
        if name == super::dynamic_section::DATA {
            // The last section may be rewritten by a host. Its own length and
            // contents are checked when it is read, so damage there cannot stop
            // the program from loading.
            check_section(name, required, &mut seen)?;
            let payload = &bytes[r.pos..];
            sections.insert(
                name,
                Section {
                    name,
                    required,
                    payload,
                },
            );
            break;
        }
        let len = uint::read_index(&mut r)?;
        let payload = r.take(len)?;
        if check_section(name, required, &mut seen)? {
            sections.insert(
                name,
                Section {
                    name,
                    required,
                    payload,
                },
            );
        }
    }
    check_ui(header, &seen)?;
    Ok(Container { header, sections })
}

/// Encode a verified compiler/assembler module as a named NXBF container.
/// All payloads share the same tables and file indices. Source language is
/// intentionally not serialized; the header describes the module's contents.
pub fn encode_module(module: &crate::Module) -> Result<Vec<u8>> {
    encode_with_libraries(module, &[])
}

/// Encode a module together with the libraries it contains, given as identities and
/// binaries in ascending order. The libraries must not contain others themselves.
pub fn encode_with_libraries(
    module: &crate::Module,
    libraries: &[(String, Vec<u8>)],
) -> Result<Vec<u8>> {
    let contained = libraries.iter().map(|(path, _)| path.as_str()).collect();
    crate::verifier::verify_with_contained(module, &contained)?;
    let mut payloads = encode_payloads(module)?;
    if !libraries.is_empty() {
        payloads.insert(LIBS, super::library_section::encode(libraries)?);
    }
    let sections: Vec<_> = payloads
        .iter()
        .map(|(&name, payload)| Section {
            name,
            required: true,
            payload,
        })
        .collect();
    let bytes = encode(
        Header {
            library: module.library,
            has_ui: module.ui.is_some(),
            jit: module.jit,
        },
        &sections,
    )?;
    // Check the emitted representation using the same verifier as the loader.
    decode_verified(&bytes)?;
    Ok(bytes)
}

// Collect the shared tables before finalizing .link. Resource mappings must
// precede state and code, and foreign files must be added before .files.
fn encode_payloads(module: &crate::Module) -> Result<BTreeMap<&'static str, Vec<u8>>> {
    use super::{
        code_section, execution_section, file_section, foreign_section, linking_section,
        state_section, ui_section,
    };
    let mut sections = BTreeMap::new();
    let mut w = linking_section::write(module)?;
    let metadata = std::mem::take(&mut w.0);
    let mut files = Vec::new();
    if !module.execution.is_empty() {
        execution_section::write(&mut w, &module.execution, &mut files)?;
        sections.insert(EXEC, std::mem::take(&mut w.0));
    }
    if !module.states.is_empty() {
        state_section::write(&mut w, &module.states)?;
        sections.insert(STATE, std::mem::take(&mut w.0));
    }
    if !module.functions.is_empty() {
        code_section::write(&mut w, &module.functions)?;
        sections.insert(CODE, std::mem::take(&mut w.0));
    }
    if let Some(payload) =
        foreign_section::encode_section(&mut w, &module.execution.foreign_bindings, &mut files)?
    {
        sections.insert(FOREIGN, payload);
    }
    if let Some(payload) = ui_section::encode_section(&mut w, module.ui.as_ref())? {
        sections.insert(UI, payload);
    }
    if !files.is_empty() {
        let entries: Vec<_> = files
            .iter()
            .map(|(path, data)| file_section::FileEntry { path, data })
            .collect();
        sections.insert(FILES, file_section::encode(&entries)?);
    }
    sections.insert(
        LINK,
        linking_section::finish(metadata, w.1.take().ok_or("missing NXBF write tables")?)?,
    );
    Ok(sections)
}

// The metadata-only reader and the full module decoder use the same .link codec.
fn read_linking<'a>(
    container: &Container<'a>,
) -> Result<(super::LinkingMetadata, Vec<crate::HostFunction>, Reader<'a>)> {
    let payload = container
        .sections
        .get(LINK)
        .ok_or("missing NXBF .link section")?
        .payload;
    let (metadata, hosts, mut reader) =
        super::linking_section::decode(payload, container.header.library)?;
    // The tables serve every section, so their expansion follows the size of all.
    let size = container.sections.values().map(|s| s.payload.len()).sum();
    let used = crate::limits::table_expansion(payload.len()).saturating_sub(reader.expanded);
    reader.expanded = crate::limits::table_expansion(size).saturating_sub(used);
    Ok((metadata, hosts, reader))
}

/// Read the linking metadata without interpreting executable or resource payloads.
/// Container framing is checked; this does not certify the complete module.
pub(super) fn read_linking_metadata(
    bytes: &[u8],
) -> Result<(crate::Language, bool, super::LinkingMetadata)> {
    let container = decode(bytes)?;
    let (metadata, _, _) = read_linking(&container)?;
    Ok((
        container.header.profile(),
        container.header.library,
        metadata,
    ))
}

/// Decode all known sections and verify the resulting module before exposing it.
/// Physical section order is irrelevant: tables and resource mappings must be
/// resolved before any dependent values or instructions are decoded.
/// This does not authorize host calls or resolve external library dependencies.
/// Libraries the module contains are verified as well, but not returned.
pub fn decode_verified(bytes: &[u8]) -> Result<crate::Module> {
    Ok(decode_with_libraries(bytes)?.0)
}

/// The binaries of the libraries a module contains, by identity. Checks only
/// their framing and linking metadata.
pub fn contained_libraries(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    Ok(contained(&decode(bytes)?)?
        .into_iter()
        .map(|(path, bytes)| (path, bytes.to_vec()))
        .collect())
}

fn contained<'a>(container: &Container<'a>) -> Result<Vec<(String, &'a [u8])>> {
    match container.sections.get(LIBS) {
        None => Ok(Vec::new()),
        Some(section) => super::library_section::decode(section.payload),
    }
}

/// Decodes and verifies a module and the libraries it contains.
pub fn decode_with_libraries(
    bytes: &[u8],
) -> Result<(crate::Module, Vec<(String, crate::Module)>)> {
    use super::{
        code_section, execution_section, file_section, foreign_section, state_section, ui_section,
        LinkingMetadata,
    };
    use crate::Module;

    let container = decode(bytes)?;
    let libraries = contained(&container)?;
    let (metadata, hosts, mut link) = read_linking(&container)?;
    let LinkingMetadata {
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
    } = metadata;
    let files = match container.sections.get(FILES) {
        Some(section) => file_section::decode(section.payload)?,
        None => Vec::new(),
    };
    let mut execution = match container.sections.get(EXEC) {
        Some(section) => execution_section::decode(section.payload, &mut link, &files)?,
        None => crate::execution::ExecutionDescriptors::default(),
    };
    execution.imports = descriptor_imports;
    execution.foreign_bindings = foreign_section::decode_section(&container, &mut link, &files)?;
    let states = match container.sections.get(STATE) {
        Some(section) => state_section::decode(section.payload, &mut link)?,
        None => Vec::new(),
    };
    let functions = match container.sections.get(CODE) {
        Some(section) => code_section::decode(section.payload, &mut link)?,
        None => Vec::new(),
    };
    let ui = ui_section::decode_section(&container, &mut link, functions.len())?;
    // The existing in-memory verifier uses profiles. Infer the execution
    // profile solely from UI presence, not the original source language.
    let language = container.header.profile();
    let module = Module {
        language,
        library: container.header.library,
        jit: container.header.jit,
        identity,
        library_version,
        dependency_versions,
        function_exports,
        type_exports,
        type_imports,
        dependencies,
        execution,
        hosts,
        imports,
        states,
        functions,
        ui,
    };
    let paths = libraries.iter().map(|(path, _)| path.as_str()).collect();
    crate::verifier::verify_with_contained(&module, &paths)?;
    if crate::execution::descriptor_exports(&module)? != descriptor_exports {
        return Err("execution descriptor export contract mismatch".into());
    }
    let libraries = libraries
        .into_iter()
        .map(|(path, bytes)| {
            let library = decode_verified(bytes).map_err(|e| format!("{path}: {e}"))?;
            Ok((path, library))
        })
        .collect::<Result<_>>()?;
    Ok((module, libraries))
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: Header = Header {
        jit: false,
        library: false,
        has_ui: false,
    };

    #[test]
    fn five_byte_header_flags_and_named_section_wire_bytes() {
        for (library, jit) in [(false, false), (true, false), (false, true), (true, true)] {
            for has_ui in [false, true] {
                let header = Header {
                    library,
                    has_ui,
                    jit,
                };
                let ui = [Section {
                    name: UI,
                    required: true,
                    payload: &[],
                }];
                let encoded = encode(header, if has_ui { &ui[..] } else { &[] }).unwrap();
                assert_eq!(
                    &encoded[..HEADER_SIZE],
                    &[
                        0x4e,
                        0x58,
                        0x42,
                        0x46,
                        library as u8 | ((has_ui as u8) << 1) | ((jit as u8) << 2)
                    ]
                );
                assert_eq!(decode(&encoded).unwrap().header, header);
            }
        }
        let data = [0x42; 1000];
        let encoded = encode(
            APP,
            &[Section {
                name: FILES,
                required: true,
                payload: &data,
            }],
        )
        .unwrap();
        assert_eq!(
            &encoded[5..17],
            &[0x0b, 6, b'.', b'f', b'i', b'l', b'e', b's', 1, 0x22, 0xe8, 3]
        );
        assert_eq!(&encoded[17..], data.as_slice());
        assert_eq!(encoded.len(), 1017);
    }

    #[test]
    fn sections_are_order_independent_and_optional_extensions_are_skipped() {
        let a = Section {
            name: CODE,
            required: true,
            payload: b"code",
        };
        let b = Section {
            name: LINK,
            required: true,
            payload: b"link",
        };
        let extra = Section {
            name: ".custom.example",
            required: false,
            payload: b"opaque",
        };
        let first = encode(APP, &[a, extra, b]).unwrap();
        let second = encode(APP, &[b, a]).unwrap();
        assert_eq!(decode(&first).unwrap(), decode(&second).unwrap());
        assert_eq!(decode(&first).unwrap().sections[CODE], a);
        assert!(encode(
            APP,
            &[Section {
                required: true,
                ..extra
            }]
        )
        .is_err());
        let mut unknown_required = encode(APP, &[extra]).unwrap();
        unknown_required[HEADER_SIZE + 2 + extra.name.len()] = REQUIRED;
        assert!(decode(&unknown_required).is_err());
    }

    #[test]
    fn duplicates_and_ui_flag_mismatches_are_rejected() {
        for name in [CODE, ".custom.example"] {
            let s = Section {
                name,
                required: false,
                payload: b"x",
            };
            assert!(encode(APP, &[s, s]).is_err());
            let mut encoded = encode(APP, &[s]).unwrap();
            let duplicate = encoded[HEADER_SIZE..].to_vec();
            encoded.extend_from_slice(&duplicate);
            assert!(decode(&encoded).is_err());
        }
        let ui = Section {
            name: UI,
            required: true,
            payload: &[],
        };
        assert!(encode(APP, &[ui]).is_err());
        let header = Header {
            has_ui: true,
            ..APP
        };
        assert!(encode(header, &[]).is_err());
        let mut encoded = encode(header, &[ui]).unwrap();
        encoded[4] = 0;
        assert!(decode(&encoded).is_err());
        assert!(decode(b"NXBF\x02").is_err());
    }

    #[test]
    fn malformed_framing_is_rejected() {
        let s = Section {
            name: CODE,
            required: true,
            payload: b"123",
        };
        let encoded = encode(APP, &[s]).unwrap();
        for end in 0..encoded.len() {
            // A complete header alone is valid framing, not a valid module.
            if end != HEADER_SIZE {
                assert!(decode(&encoded[..end]).is_err());
            }
        }
        for (offset, value) in [
            (0, 0),
            (4, 0x80),
            (5, 0xff),
            (6, 0),
            (7, 0xff),
            (12, 0x80),
            (14, 0xff),
        ] {
            let mut bad = encoded.clone();
            bad[offset] = value;
            assert!(decode(&bad).is_err(), "offset {offset}");
        }
        assert!(decode(b"NXBF\x00\x22\x01\x00x\x00\x0b\x00").is_err());
        let mut oversized = b"NXBF\x00\x27".to_vec();
        oversized.extend([0; 63]);
        oversized.push(1);
        assert!(decode(&oversized).is_err());
    }

    #[test]
    fn variable_lengths_and_utf8_names() {
        let name = format!(".custom.{}", "ä".repeat(130));
        let payload = vec![0x42; 65_536];
        let extra = Section {
            name: &name,
            required: false,
            payload: &payload,
        };
        let encoded = encode(APP, &[extra]).unwrap();
        assert_eq!(encoded[HEADER_SIZE], 0x22); // byte length, not character count
        let len_offset = HEADER_SIZE + 3 + name.len() + 1;
        assert_eq!(&encoded[len_offset..len_offset + 5], &[0x23, 0, 0, 1, 0]);
        assert!(decode(&encoded).unwrap().sections.is_empty());
        let files = Section {
            name: FILES,
            required: true,
            payload: &payload,
        };
        assert_eq!(
            decode(&encode(APP, &[files]).unwrap()).unwrap().sections[FILES].payload,
            payload.as_slice()
        );
    }
}

#[cfg(test)]
mod verification_tests {
    use super::*;
    use crate::{
        Function, Id, Language, LibraryVersion, Module, Op, Signature, State, Storage, Value,
    };

    fn app() -> Module {
        Module {
            jit: false,
            language: Language::PlusPlus,
            library: false,
            identity: None,
            library_version: None,
            dependency_versions: Default::default(),
            function_exports: vec![],
            type_exports: vec![],
            type_imports: vec![],
            dependencies: vec![],
            execution: Default::default(),
            hosts: vec![],
            imports: vec![],
            states: vec![],
            ui: None,
            functions: vec![Function {
                id: Id::symbol("function", "Main"),
                name: "Main".into(),
                exported: true,
                asynchronous: false,
                owner: None,
                signature: Signature {
                    args: vec![],
                    result: None,
                },
                locals: vec![],
                code: vec![Op::Return],
            }],
        }
    }

    // Build fixtures with the already implemented codecs, deliberately without
    // semantic pre-verification so invalid cross-section references can be tested.
    fn fixture(m: &Module) -> BTreeMap<&'static str, Vec<u8>> {
        encode_payloads(m).unwrap()
    }

    fn container(m: &Module, sections: &BTreeMap<&'static str, Vec<u8>>) -> Vec<u8> {
        let entries: Vec<_> = sections
            .iter()
            .rev()
            .map(|(&name, payload)| Section {
                name,
                required: true,
                payload,
            })
            .collect();
        encode(
            Header {
                jit: false,
                library: m.library,
                has_ui: m.ui.is_some(),
            },
            &entries,
        )
        .unwrap()
    }

    #[test]
    fn verified_application_with_optional_sections_and_unordered_payloads() {
        let m = app();
        let mut sections = fixture(&m);
        sections.remove(EXEC);
        sections.remove(STATE);
        let decoded = decode_verified(&container(&m, &sections)).unwrap();
        assert_eq!(decoded.language, Language::PlusPlus);
        assert_eq!(decoded.functions, m.functions);
        assert!(decoded.execution.is_empty());
        let code = sections.remove(CODE).unwrap();
        assert!(decode_verified(&container(&m, &sections)).is_err());
        sections.insert(CODE, code);
        sections.remove(LINK);
        assert!(decode_verified(&container(&m, &sections)).is_err());
    }

    #[test]
    fn resource_references_resolve_before_code_and_state() {
        let mut m = app();
        let value = Value::text("resource text").unwrap();
        m.execution.source_features = Some(crate::features::SOURCE_RESOURCES);
        m.execution
            .embedded_resources
            .push(crate::execution::EmbeddedResource {
                name: "Text".into(),
                data: b"resource text".to_vec(),
                text: true,
            });
        m.states.push(State {
            name: "Saved".into(),
            storage: Storage::State,
            initial: value.clone(),
        });
        m.functions[0].code = vec![
            Op::Const(value),
            Op::Pop,
            Op::LoadState(0),
            Op::Pop,
            Op::Return,
        ];
        let mut sections = fixture(&m);
        let decoded = decode_verified(&container(&m, &sections)).unwrap();
        assert_eq!(decoded.execution, m.execution);
        assert_eq!(decoded.states, m.states);
        assert_eq!(decoded.functions, m.functions);
        let exec = sections.remove(EXEC).unwrap();
        assert!(decode_verified(&container(&m, &sections)).is_err());
        sections.insert(EXEC, exec);
        sections.remove(FILES);
        assert!(decode_verified(&container(&m, &sections)).is_err());
    }

    #[test]
    fn semantic_verification_rejects_missing_state_and_export_targets() {
        let mut m = app();
        m.functions[0].code = vec![Op::LoadState(0), Op::Pop, Op::Return];
        assert!(decode_verified(&container(&m, &fixture(&m))).is_err());
        m.library = true;
        m.identity = Some("demo/library".into());
        m.library_version = Some(LibraryVersion {
            major: 1,
            minor: 0,
            patch: 0,
        });
        m.functions[0].code = vec![Op::Return];
        m.function_exports.push(crate::FunctionExport {
            name: "Main".into(),
            version: crate::SymbolVersion::INITIAL,
            target: m.functions[0].id,
            default: true,
            asynchronous: false,
            signature: m.functions[0].signature.clone(),
        });
        let sections = fixture(&m);
        assert!(decode_verified(&container(&m, &sections)).is_ok());
        m.function_exports[0].target = Id::symbol("function", "Missing");
        assert!(decode_verified(&container(&m, &fixture(&m))).is_err());
    }

    #[test]
    fn ui_profile_and_missing_callback_are_verified() {
        let mut m = app();
        m.functions.clear();
        m.language = Language::Sharp;
        m.ui = Some(crate::ui::View {
            virtual_root: true,
            nodes: vec![],
            computed: vec![],
            components: vec![],
            hooks: [None; 5],
            timers: vec![],
            host: vec![],
        });
        let decoded = decode_verified(&container(&m, &fixture(&m))).unwrap();
        assert_eq!(decoded.language, Language::Sharp);
        assert_eq!(decoded.ui, m.ui);
        m.ui.as_mut().unwrap().hooks[0] = Some(Id::symbol("function", "Missing"));
        assert!(decode_verified(&container(&m, &fixture(&m))).is_err());
    }

    #[test]
    fn descriptor_exports_must_match_execution_declarations() {
        let mut m = app();
        m.library = true;
        m.identity = Some("demo/library".into());
        m.library_version = Some(LibraryVersion {
            major: 1,
            minor: 0,
            patch: 0,
        });
        m.functions.clear();
        m.execution
            .contexts
            .push(crate::execution::ContextDescriptor {
                id: Id::symbol("context", "Data"),
                name: "Data".into(),
                version: crate::SymbolVersion::INITIAL,
                slots: vec![],
                members: vec![],
            });
        let mut sections = fixture(&m);
        assert!(decode_verified(&container(&m, &sections)).is_ok());
        sections.remove(EXEC);
        let error = decode_verified(&container(&m, &sections)).err().unwrap();
        assert!(error.contains("execution descriptor export contract mismatch"));
    }

    #[test]
    fn foreign_contracts_and_files_are_verified_against_code() {
        use crate::foreign::{namespace, ForeignBinding, ForeignContract, ForeignLanguage};
        let mut m = app();
        m.execution.source_features = Some(0);
        let namespace = namespace(None, "Script");
        let signature = Signature {
            args: vec![],
            result: None,
        };
        let id = Id::symbol(&namespace, "Run");
        m.hosts.push(crate::HostFunction {
            id,
            alias: namespace.clone(),
            name: "Run".into(),
            signature: signature.clone(),
        });
        m.functions[0].code = vec![Op::CallHost(id), Op::Return];
        m.execution.foreign_bindings.push(ForeignBinding {
            block: Id::symbol("foreign-block", &namespace),
            name: "Script".into(),
            namespace,
            language: ForeignLanguage::Python,
            entry: "main.py".into(),
            files: [("main.py".into(), b"def Run(): pass".to_vec())]
                .into_iter()
                .collect(),
            functions: vec![ForeignContract {
                id,
                name: "Run".into(),
                asynchronous: false,
                signature: signature.clone(),
            }],
            callbacks: vec![],
        });
        let mut sections = fixture(&m);
        if cfg!(target_arch = "wasm32") {
            assert!(decode_verified(&container(&m, &sections)).is_err());
            return;
        }
        if !cfg!(feature = "vmscript") {
            assert_eq!(
                decode_verified(&container(&m, &sections)).unwrap_err(),
                crate::foreign::VMSCRIPT_UNAVAILABLE
            );
            return;
        }
        assert!(decode_verified(&container(&m, &sections)).is_ok());
        sections.remove(FILES);
        assert!(decode_verified(&container(&m, &sections)).is_err());
        m.execution.foreign_bindings[0]
            .callbacks
            .push(ForeignContract {
                id: Id::symbol("function", "Missing"),
                name: "Missing".into(),
                asynchronous: false,
                signature,
            });
        assert!(decode_verified(&container(&m, &fixture(&m))).is_err());
    }

    #[test]
    fn known_optional_sections_are_still_decoded() {
        let m = app();
        let sections = fixture(&m);
        let mut entries: Vec<_> = sections
            .iter()
            .filter(|(&name, _)| name != STATE)
            .map(|(&name, payload)| Section {
                name,
                required: true,
                payload,
            })
            .collect();
        entries.push(Section {
            name: ".custom.example",
            required: false,
            payload: b"opaque",
        });
        let header = Header {
            jit: false,
            library: false,
            has_ui: false,
        };
        assert!(decode_verified(&encode(header, &entries).unwrap()).is_ok());
        entries.push(Section {
            name: STATE,
            required: false,
            payload: b"\xff",
        });
        assert!(decode_verified(&encode(header, &entries).unwrap()).is_err());
    }
}
