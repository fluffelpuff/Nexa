//! NXBF .link payload: table byte length, module-wide tables, linking
//! metadata, then host function contracts. Container framing is in `nxbf`.
//! Full module verification remains necessary before linking or execution.
use super::*;

/// Start collecting the module-wide tables and indexed linking metadata.
/// Other section writers must keep using these same tables until `finish`.
pub(super) fn write(m: &Module) -> Result<Writer> {
    let mut w = Writer(Vec::new(), Some(WriteTables::new_nxbf()));
    encode_linking(&mut w, m)?;
    write_hosts(&mut w, &m.hosts)?;
    Ok(w)
}

/// Finalize the .link payload only after every section has interned its
/// symbols, types and signatures. The table length uses the shared UInt codec.
pub(super) fn finish(metadata: Vec<u8>, tables: WriteTables) -> Result<Vec<u8>> {
    if tables.expanded > MAX_TABLE_EXPANSION {
        return Err("binary table expansion budget exceeded".into());
    }
    let table_bytes = tables.encode();
    let mut out = Vec::new();
    uint::write_index(&mut out, table_bytes.len());
    let size = crate::limits::add_size(table_bytes.len(), metadata.len())?;
    out.try_reserve(size)
        .map_err(|_| "NXBF linking allocation failed")?;
    out.extend_from_slice(&table_bytes);
    out.extend_from_slice(&metadata);
    Ok(out)
}

/// Read .link independently of the executable payloads. Return the reader
/// with its validated tables and remaining expansion budget for other sections.
pub(super) fn decode(
    payload: &[u8],
    library: bool,
) -> Result<(LinkingMetadata, Vec<HostFunction>, Reader<'_>)> {
    let mut r = Reader::raw(payload);
    let len = r.index()?;
    let table_bytes = r.take(len)?;
    load_linking_tables(&mut r, table_bytes)?;
    let metadata = decode_linking(&mut r)?;
    let hosts = read_hosts(&mut r)?;
    if r.pos != payload.len() {
        return Err("trailing linking section bytes".into());
    }
    if library && metadata.identity.is_none() {
        return Err("invalid library identity: missing module identity".into());
    }
    Ok((metadata, hosts, r))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module() -> Module {
        let ty = Type::Struct("Record".into(), vec![("number".into(), Type::Int)].into());
        let signature = Signature {
            args: vec![ty.clone()],
            result: Some(ty.clone()),
        };
        let version = LibraryVersion {
            major: 2,
            minor: 3,
            patch: 4,
        };
        let export = type_exports::TypeExport {
            name: "Record".into(),
            version: SymbolVersion::INITIAL,
            default: true,
            ty,
            interface: false,
            methods: vec![],
        };
        Module {
            language: Language::PlusPlus,
            library: true,
            identity: Some("demo/library".into()),
            library_version: Some(version),
            dependency_versions: [("demo/dependency".into(), version)].into_iter().collect(),
            function_exports: vec![FunctionExport {
                name: "Work".into(),
                version: SymbolVersion::INITIAL,
                target: Id::symbol("function", "Work"),
                default: true,
                asynchronous: false,
                signature: signature.clone(),
            }],
            type_exports: vec![export.clone()],
            type_imports: vec![type_exports::TypeImport {
                path: "demo/dependency".into(),
                contract: export,
            }],
            dependencies: vec!["demo/dependency".into()],
            execution: ExecutionDescriptors::default(),
            hosts: vec![HostFunction {
                id: Id::symbol("host", "Calculate"),
                alias: "demo/host".into(),
                name: "Calculate".into(),
                signature: signature.clone(),
            }],
            imports: vec![Import {
                id: Id::symbol("import", "Other"),
                target: Id::symbol("function", "Other"),
                asynchronous: false,
                alias: "demo/dependency".into(),
                symbol: "Other".into(),
                symbol_version: Some(SymbolVersion::INITIAL),
                signature,
            }],
            states: vec![],
            functions: vec![],
            ui: None,
        }
    }

    #[test]
    fn named_linking_payload_roundtrip_and_shared_tables() {
        let m = module();
        let mut w = write(&m).unwrap();
        // The metadata starts with identity present and the variable path length.
        assert_eq!(&w.0[..3], &[1, 0x0b, 12]);
        let metadata = std::mem::take(&mut w.0);
        let later_symbol = Id::symbol("function", "Later");
        w.id(later_symbol);
        let code = std::mem::take(&mut w.0);
        let payload = finish(metadata, w.1.take().unwrap()).unwrap();
        let header = nxbf::Header {
            library: true,
            has_ui: false,
        };
        let bytes = nxbf::encode(
            header,
            &[
                nxbf::Section {
                    name: nxbf::CODE,
                    required: true,
                    payload: &code,
                },
                nxbf::Section {
                    name: nxbf::LINK,
                    required: true,
                    payload: &payload,
                },
            ],
        )
        .unwrap();
        let container = nxbf::decode(&bytes).unwrap();
        let (link, hosts, r) = decode(
            container.sections[nxbf::LINK].payload,
            container.header.library,
        )
        .unwrap();
        assert_eq!(link.identity, m.identity);
        assert_eq!(link.library_version, m.library_version);
        assert_eq!(link.dependency_versions, m.dependency_versions);
        assert_eq!(link.dependencies, m.dependencies);
        assert_eq!(link.function_exports, m.function_exports);
        assert_eq!(link.type_exports, m.type_exports);
        assert_eq!(link.type_imports, m.type_imports);
        assert_eq!(link.imports, m.imports);
        assert_eq!(hosts, m.hosts);
        assert_eq!(
            link.descriptor_exports,
            crate::execution::descriptor_exports(&m).unwrap()
        );
        assert_eq!(link.descriptor_imports, m.execution.imports);
        let mut code_reader = Reader::raw(container.sections[nxbf::CODE].payload);
        code_reader.tables = r.tables;
        code_reader.expanded = r.expanded;
        assert_eq!(code_reader.id().unwrap(), later_symbol);
        assert_eq!(code_reader.pos, code.len());
    }

    #[test]
    fn linking_payload_bounds_and_invalid_tables() {
        let w = write(&module()).unwrap();
        let payload = finish(w.0, w.1.unwrap()).unwrap();
        for end in 0..payload.len() {
            assert!(decode(&payload[..end], true).is_err());
        }
        let mut trailing = payload.clone();
        trailing.push(0);
        assert!(decode(&trailing, true).is_err());
        let mut r = Reader::raw(&payload);
        let len = r.index().unwrap();
        let mut corrupt = payload.clone();
        corrupt[r.pos] = 0xff; // invalid symbol table count tag
        assert!(decode(&corrupt, true).is_err());
        assert!(len > 0);
        let mut m = module();
        m.library = false;
        m.identity = None;
        m.library_version = None;
        let w = write(&m).unwrap();
        let payload = finish(w.0, w.1.unwrap()).unwrap();
        assert!(decode(&payload, false).is_ok());
        assert!(decode(&payload, true).is_err());
    }

    #[test]
    fn variable_host_name_and_signature_counts() {
        let mut m = module();
        m.hosts[0].name = "x".repeat(256);
        m.hosts[0].signature.args = vec![Type::Int; 256];
        let w = write(&m).unwrap();
        assert!(w.0.windows(3).any(|b| b == [0x22, 0, 1]));
        let payload = finish(w.0, w.1.unwrap()).unwrap();
        assert_eq!(decode(&payload, true).unwrap().1, m.hosts);
    }
}
