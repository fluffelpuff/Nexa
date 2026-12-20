//! Test-only helpers: logic regression cases have a separate, valid NX# view.
//! No production compiler or VM bypass is used. Profile tests call the real APIs directly.
#![allow(dead_code)]
use nexa::contracts;

/// Clones `base` (`&contracts::Registry`) and registers the test root if absent. Returns a registry
/// without mutating the caller; panics if registration fails.
fn registry(base: &contracts::Registry) -> contracts::Registry {
    let mut r = base.clone();
    let root = contracts::Component::named("testRoot");
    if r.component(root.id).is_none() {
        r.register_component(root).unwrap();
    }
    r
}
/// Test-facing compilation helpers that delegate to the production compiler.
pub mod compiler {
    use nexa::{contracts, Module, Result};

    /// Compiles test `sources` (`&[&str]`) as an application or `library` (`bool`) with named
    /// binary `libs` (`&[(String, Vec<u8>)]`). Returns `Result<Module>`; forwards compilation
    /// errors using a default registry.
    pub fn compile(sources: &[&str], library: bool, libs: &[(String, Vec<u8>)]) -> Result<Module> {
        compile_with_registry(sources, library, libs, &contracts::Registry::default())
    }

    /// Compiles test `sources` (`&[&str]`) in the selected `library` mode (`bool`), with dependency
    /// `libs` (`&[(String, Vec<u8>)]`) and registry `r` (`&contracts::Registry`). Returns
    /// `Result<Module>` without a named library identity; forwards compiler errors.
    pub fn compile_with_registry(
        sources: &[&str],
        library: bool,
        libs: &[(String, Vec<u8>)],
        r: &contracts::Registry,
    ) -> Result<Module> {
        compile_named(sources, library, None, libs, r)
    }

    /// Compiles `sources` (`&[&str]`), `library` mode (`bool`), optional library `identity`
    /// (`Option<&str>`), dependency `libs` (`&[(String, Vec<u8>)]`) and registry `r`
    /// (`&contracts::Registry`). Returns `Result<Module>`; forwards compiler errors. Adds a valid
    /// test view to application inputs lacking a Main component, without altering the caller's
    /// sources or registry.
    pub fn compile_named(
        sources: &[&str],
        library: bool,
        identity: Option<&str>,
        libs: &[(String, Vec<u8>)],
        r: &contracts::Registry,
    ) -> Result<Module> {
        let mut sources = sources.to_vec();
        // Supply a valid NX# view only for logic fixtures; never bypass the production compiler.
        if !library && !sources.iter().any(|s| s.contains("component Main")) {
            sources.push("component Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n");
        }
        nexa_compiler::compiler::compile_named(
            &sources,
            library,
            identity,
            libs,
            &super::registry(r),
        )
    }
}
/// Test-facing linker facade that supplies the test root contract.
pub struct Program;
impl Program {
    /// Links application bytes `app` (`&[u8]`) with named library binaries `libs` (`&[(String,
    /// Vec<u8>)]`). Returns `nexa::Result<nexa::linker::Program>` using the default test registry;
    /// forwards linker errors.
    pub fn link(app: &[u8], libs: &[(String, Vec<u8>)]) -> nexa::Result<nexa::linker::Program> {
        Self::link_with_registry(app, libs, &contracts::Registry::default())
    }

    /// Links `app` (`&[u8]`) and named binary `libs` (`&[(String, Vec<u8>)]`) using an augmented
    /// copy of `r` (`&contracts::Registry`). Returns `nexa::Result<nexa::linker::Program>`;
    /// forwards linker errors without changing the caller's registry.
    pub fn link_with_registry(
        app: &[u8],
        libs: &[(String, Vec<u8>)],
        r: &contracts::Registry,
    ) -> nexa::Result<nexa::linker::Program> {
        nexa::linker::Program::link_with_registry(app, libs, &registry(r))
    }
}

/// Locate a known payload using the production NXBF framing decoder.
pub fn section_offset(bytes: &[u8], name: &str) -> (usize, usize) {
    let container = nexa::binary::nxbf::decode(bytes).unwrap();
    let payload = container.sections[name].payload;
    (
        payload.as_ptr() as usize - bytes.as_ptr() as usize,
        payload.len(),
    )
}

/// Rebuild a container with one changed payload, retaining the original flags.
pub fn replace_section(bytes: &[u8], name: &str, payload: &[u8]) -> Vec<u8> {
    use nexa::binary::nxbf;
    let container = nxbf::decode(bytes).unwrap();
    let sections: Vec<_> = container
        .sections
        .values()
        .map(|section| nxbf::Section {
            name: section.name,
            required: section.required,
            payload: if section.name == name {
                payload
            } else {
                section.payload
            },
        })
        .collect();
    nxbf::encode(container.header, &sections).unwrap()
}

/// A test fixture's small variable UInt prefix (up to 32 bits).
pub fn small_uint(bytes: &[u8]) -> (usize, usize) {
    match bytes[0] {
        0x0b => (bytes[1] as usize, 2),
        0x22 => (
            u16::from_le_bytes(bytes[1..3].try_into().unwrap()) as usize,
            3,
        ),
        0x23 => (
            u32::from_le_bytes(bytes[1..5].try_into().unwrap()) as usize,
            5,
        ),
        _ => panic!("unexpected UInt tag in test fixture"),
    }
}
