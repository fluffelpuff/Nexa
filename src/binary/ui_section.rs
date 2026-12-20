//! NXBF .ui payload: root and component templates, including virtual views.
//! The existing UI field codec and semantic verification remain shared.
use super::*;

/// Produce the optional named section using the module-wide .link tables.
/// Preserve the preceding writer payload; an absent view needs no section.
pub(super) fn encode_section(w: &mut Writer, view: Option<&ui::View>) -> Result<Option<Vec<u8>>> {
    let Some(view) = view else {
        return Ok(None);
    };
    if !w.1.as_ref().is_some_and(|tables| tables.variable_counts) {
        return Err("NXBF UI requires shared NXBF tables".into());
    }
    let previous = std::mem::take(&mut w.0);
    let result = write_ui(w, Some(view));
    let payload = std::mem::replace(&mut w.0, previous);
    result?;
    Ok(Some(payload))
}

/// Decode a bounded named UI payload after .link and .code. The function
/// count preserves the existing shared timer/computed callback bound.
/// Full module verification is still required before rendering or execution.
pub(super) fn decode_section<'a>(
    container: &nxbf::Container<'a>,
    link: &mut Reader<'a>,
    function_count: usize,
) -> Result<Option<ui::View>> {
    let payload = container.sections.get(nxbf::UI);
    if container.header.has_ui != payload.is_some() {
        return Err("NXBF UI flag does not match .ui section".into());
    }
    let Some(payload) = payload else {
        return Ok(None);
    };
    if !link
        .tables
        .as_ref()
        .is_some_and(|tables| tables.variable_counts)
    {
        return Err("NXBF UI requires shared NXBF tables".into());
    }
    let mut section = Reader::raw(payload.payload);
    section.tables = link.tables.clone();
    section.expanded = link.expanded;
    let view = read_ui(&mut section, function_count)?.ok_or("empty NXBF UI section")?;
    if section.pos != payload.payload.len() {
        return Err("trailing UI section bytes".into());
    }
    link.expanded = section.expanded;
    Ok(Some(view))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str) -> Id {
        Id::symbol("ui-test", name)
    }

    fn empty(virtual_root: bool) -> ui::View {
        ui::View {
            virtual_root,
            nodes: vec![],
            computed: vec![],
            components: vec![],
            hooks: [None; 5],
            timers: vec![],
            host: vec![],
        }
    }

    // Codec fixture, not a semantically verified executable template.
    fn fixture() -> ui::View {
        let mut v = empty(false);
        v.hooks[0] = Some(id("mount"));
        v.timers.push(ui::TimerDef {
            handler: id("timer"),
            interval_ms: 1000,
            repeat: true,
        });
        v.computed.push(id("computed"));
        for kind in [
            ui::NodeKind::Host,
            ui::NodeKind::Custom,
            ui::NodeKind::If(id("condition")),
            ui::NodeKind::Else,
            ui::NodeKind::For {
                source: id("source"),
                key: id("key"),
            },
            ui::NodeKind::Outlet(id("slot")),
        ] {
            v.nodes.push(ui::Node {
                component: id("component"),
                sensitive: true,
                parent: Some(256),
                slot: Some(id("slot")),
                kind,
                bindings: vec![ui::Binding {
                    property: id("prop"),
                    function: id("value"),
                }],
                listeners: vec![ui::Listener {
                    event: id("event"),
                    handler: id("handler"),
                    arguments: Some(vec![id("argument")]),
                    guards: vec![(id("guard"), false)],
                }],
            });
        }
        v.components.push(ui::ComponentDef {
            virtual_component: true,
            id: id("component"),
            name: "Widget".into(),
            exported: true,
            version: SymbolVersion::INITIAL,
            default: true,
            external: Some(("demo/library".into(), id("external"))),
            prop_names: vec!["value".into()],
            slot_names: vec!["body".into()],
            events: vec![ui::EventDef {
                id: id("event"),
                name: "Changed".into(),
                args: vec![Type::Struct(
                    "Record".into(),
                    vec![("value".into(), Type::Int)].into(),
                )],
            }],
            props: vec![ui::PropDef {
                id: id("prop"),
                state: 256,
            }],
            slots: vec![id("slot")],
            initializers: vec![ui::Initializer {
                state: 512,
                function: id("init"),
            }],
            computed: vec![id("componentComputed")],
            nodes: vec![],
            hooks: [None; 5],
            timers: vec![ui::TimerDef {
                handler: id("componentTimer"),
                interval_ms: 250,
                repeat: false,
            }],
        });
        v
    }

    fn payload(view: &ui::View) -> (Vec<u8>, Vec<u8>) {
        let mut w = Writer(vec![42], Some(WriteTables::new_nxbf()));
        let bytes = encode_section(&mut w, Some(view)).unwrap().unwrap();
        assert_eq!(w.0, [42]);
        (bytes, w.1.unwrap().encode())
    }

    fn container<'a>(bytes: &'a [u8], library: bool) -> nxbf::Container<'a> {
        nxbf::Container {
            header: nxbf::Header {
                library,
                has_ui: true,
            },
            sections: [(
                nxbf::UI,
                nxbf::Section {
                    name: nxbf::UI,
                    required: true,
                    payload: bytes,
                },
            )]
            .into_iter()
            .collect(),
        }
    }

    #[test]
    fn named_ui_roundtrip_with_shared_tables_and_budget() {
        let expected = fixture();
        let m = Module {
            language: Language::Sharp,
            library: false,
            identity: None,
            library_version: None,
            dependency_versions: Default::default(),
            function_exports: vec![],
            type_exports: vec![],
            type_imports: vec![],
            dependencies: vec![],
            hosts: vec![],
            imports: vec![],
            states: vec![],
            functions: vec![],
            ui: Some(expected.clone()),
            execution: ExecutionDescriptors::default(),
        };
        let mut w = linking_section::write(&m).unwrap();
        let metadata = std::mem::take(&mut w.0);
        let bytes = encode_section(&mut w, m.ui.as_ref()).unwrap().unwrap();
        let link_payload = linking_section::finish(metadata, w.1.take().unwrap()).unwrap();
        let binary = nxbf::encode(
            nxbf::Header {
                library: false,
                has_ui: true,
            },
            &[
                nxbf::Section {
                    name: nxbf::UI,
                    required: true,
                    payload: &bytes,
                },
                nxbf::Section {
                    name: nxbf::LINK,
                    required: true,
                    payload: &link_payload,
                },
            ],
        )
        .unwrap();
        let container = nxbf::decode(&binary).unwrap();
        let (_, _, mut link) =
            linking_section::decode(container.sections[nxbf::LINK].payload, false).unwrap();
        let before = link.expanded;
        assert_eq!(
            decode_section(&container, &mut link, 4).unwrap(),
            Some(expected)
        );
        assert!(link.expanded < before);
        link.expanded = 0;
        assert!(decode_section(&container, &mut link, 4).is_err());
    }

    #[test]
    fn named_ui_optional_visual_virtual_and_library_views() {
        let mut w = Writer(vec![42], Some(WriteTables::new_nxbf()));
        assert!(encode_section(&mut w, None).unwrap().is_none());
        assert_eq!(w.0, [42]);
        let mut absent = nxbf::Container {
            header: nxbf::Header {
                library: false,
                has_ui: false,
            },
            sections: Default::default(),
        };
        assert!(decode_section(&absent, &mut Reader::raw(&[]), 0)
            .unwrap()
            .is_none());
        absent.header.has_ui = true;
        assert!(decode_section(&absent, &mut Reader::raw(&[]), 0).is_err());
        for (library, virtual_root) in [(false, false), (false, true), (true, false)] {
            let view = empty(virtual_root);
            let (bytes, tables) = payload(&view);
            let mut link = Reader::raw(&[]);
            load_linking_tables(&mut link, &tables).unwrap();
            assert_eq!(bytes[0], if virtual_root { 2 } else { 1 });
            assert_eq!(
                decode_section(&container(&bytes, library), &mut link, 0).unwrap(),
                Some(view)
            );
        }
    }

    #[test]
    fn named_ui_rejects_bad_payloads_and_callback_counts() {
        let (bytes, tables) = payload(&fixture());
        let mut link = Reader::raw(&[]);
        load_linking_tables(&mut link, &tables).unwrap();
        for end in 0..bytes.len() {
            assert!(decode_section(&container(&bytes[..end], false), &mut link, 4).is_err());
        }
        assert!(decode_section(&container(&bytes, false), &mut link, 3).is_err());
        for invalid in [&[0][..], &[3][..]] {
            assert!(decode_section(&container(invalid, false), &mut link, 4).is_err());
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(decode_section(&container(&trailing, false), &mut link, 4).is_err());
        assert!(decode_section(&container(&bytes, false), &mut Reader::raw(&[]), 4).is_err());
    }

    #[test]
    fn ui_parent_indices_use_variable_width_but_keep_internal_type() {
        let node = ui::Node {
            component: id("component"),
            sensitive: false,
            parent: Some(256),
            slot: Some(id("slot")),
            kind: ui::NodeKind::Host,
            bindings: vec![],
            listeners: vec![],
        };
        let mut w = Writer(Vec::new(), Some(WriteTables::new_nxbf()));
        write_nodes(&mut w, &[node.clone()]).unwrap();
        assert_eq!(&w.0[6..9], &[0x22, 0, 1]);
        let tables = w.1.unwrap().encode();
        let mut bytes = w.0;
        let mut r = Reader::raw(&bytes);
        load_linking_tables(&mut r, &tables).unwrap();
        assert_eq!(read_nodes(&mut r).unwrap(), vec![node]);
        bytes.splice(6..9, [0x23, 0, 0, 1, 0]);
        let mut r = Reader::raw(&bytes);
        load_linking_tables(&mut r, &tables).unwrap();
        assert!(read_nodes(&mut r).is_err());
    }

    #[test]
    fn existing_ui_codec_preserves_fixed_width_layout() {
        let view = empty(false);
        let mut w = Writer(Vec::new(), None);
        write_ui(&mut w, Some(&view)).unwrap();
        assert_eq!(w.0, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let mut r = Reader::raw(&w.0);
        assert_eq!(read_ui(&mut r, 0).unwrap(), Some(view));
        assert_eq!(r.pos, w.0.len());
        let node = ui::Node {
            component: id("component"),
            sensitive: false,
            parent: Some(256),
            slot: Some(id("slot")),
            kind: ui::NodeKind::Host,
            bindings: vec![],
            listeners: vec![],
        };
        let mut w = Writer(Vec::new(), None);
        write_nodes(&mut w, &[node.clone()]).unwrap();
        assert_eq!(&w.0[20..22], &[0, 1]);
        assert_eq!(read_nodes(&mut Reader::raw(&w.0)).unwrap(), vec![node]);
    }
}
