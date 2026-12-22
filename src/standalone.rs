//! Standalone payload container. NXBF modules are stored without re-encoding.
use crate::{binary, embedded, foreign::BuildFeatures, linker, Result};
use sha2::{Digest, Sha256};

pub const HEADER_SIZE: usize = 120;
const MAGIC: &[u8; 8] = b"NXPAY001";
const FINGERPRINT: &[u8] = include_bytes!("../ABI-FINGERPRINT");

/// Template target identifiers: OS/architecture pairs, independent of the build host.
pub const TARGETS: &[(&str, u32, u16)] = &[
    ("linux-x86_64", 1, 62),
    ("linux-arm64", 2, 183),
    ("android-x86_64", 3, 62),
    ("android-arm64", 4, 183),
    ("freebsd-x86_64", 5, 62),
    ("freebsd-arm64", 6, 183),
    ("netbsd-x86_64", 7, 62),
    ("netbsd-arm64", 8, 183),
    ("windows-x86_64", 9, 0x8664),
    ("windows-arm64", 10, 0xaa64),
    ("macos-x86_64", 11, 7),
    ("macos-arm64", 12, 12),
];

pub const fn empty_header(target: u32) -> [u8; HEADER_SIZE] {
    empty_header_for(target, BuildFeatures::NONE)
}

/// The previously reserved byte records which language adapters are actually
/// compiled into this VM template. It is not a guest-controlled feature grant.
pub const fn empty_header_for(target: u32, build: BuildFeatures) -> [u8; HEADER_SIZE] {
    let mut out = [0; HEADER_SIZE];
    let mut i = 0;
    while i < 8 {
        out[i] = MAGIC[i];
        i += 1;
    }
    out[8] = 1; // little-endian container version
    out[9] = build.bits();
    let bytes = target.to_le_bytes();
    i = 0;
    while i < 4 {
        out[12 + i] = bytes[i];
        i += 1;
    }
    i = 0;
    while i < 64 {
        out[56 + i] = FINGERPRINT[i];
        i += 1;
    }
    out
}

pub fn template_features(header: &[u8], target: u32) -> Result<BuildFeatures> {
    let build = BuildFeatures::from_bits(*header.get(9).ok_or("truncated standalone header")?)?;
    if header != empty_header_for(target, build).as_slice() {
        return Err("invalid or populated standalone template header".into());
    }
    Ok(build)
}

pub fn populated_header(target: u32, payload: &[u8]) -> Result<[u8; HEADER_SIZE]> {
    populated_header_for(target, payload, BuildFeatures::NONE)
}

pub fn populated_header_for(
    target: u32,
    payload: &[u8],
    build: BuildFeatures,
) -> Result<[u8; HEADER_SIZE]> {
    if payload.is_empty() {
        return Err("empty standalone payload".into());
    }
    let mut out = empty_header_for(target, build);
    out[16..24].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    out[24..56].copy_from_slice(&Sha256::digest(payload));
    Ok(out)
}

pub fn validate_header(header: &[u8], target: u32, payload: &[u8]) -> Result<()> {
    let build = BuildFeatures::from_bits(*header.get(9).ok_or("truncated standalone header")?)?;
    if header != populated_header_for(target, payload, build)?.as_slice() {
        return Err("invalid standalone header, target, fingerprint or payload digest".into());
    }
    Ok(())
}

pub type Libraries = Vec<(String, Vec<u8>)>;

fn append_module(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(bytes);
}

/// Include only reachable non-bundled Nexa libraries. The standard catalog is
/// already compiled into the payload VM and must not be supplied a second time.
pub fn pack(root: &[u8], libraries: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    pack_impl(root, libraries, None)
}

/// The compiler checks the selected payload VM, not its own Cargo features.
pub fn pack_for_build(
    root: &[u8],
    libraries: &[(String, Vec<u8>)],
    build: BuildFeatures,
) -> Result<Vec<u8>> {
    pack_impl(root, libraries, Some(build))
}

fn pack_impl(
    root: &[u8],
    libraries: &[(String, Vec<u8>)],
    build: Option<BuildFeatures>,
) -> Result<Vec<u8>> {
    let (app, contained) = binary::nxbf::decode_with_libraries(root)?;
    if app.library {
        return Err("standalone root must be an app".into());
    }
    linker::Program::check_links(root, libraries)?;
    let mut modules = linker::Libraries::collect(contained, libraries)?.modules;
    embedded::complete(&mut modules, &app.dependencies)?;
    let order = linker::dependency_order(&app, &modules)?;
    if let Some(build) = build {
        build
            .verify_module(&app)
            .map_err(|e| format!("standalone template: {e}"))?;
        for path in &order {
            build
                .verify_module(modules.get(path).ok_or("missing library")?)
                .map_err(|e| format!("standalone template {path}: {e}"))?;
        }
    }
    let mut included = Vec::new();
    for (name, bytes) in libraries {
        // A file may only be needed for a library it contains.
        let inner = binary::nxbf::contained_libraries(bytes)?;
        let names = std::iter::once(name).chain(inner.iter().map(|(path, _)| path));
        let position = names
            .filter_map(|name| order.iter().position(|path| path == name))
            .min();
        if let Some(position) = position {
            included.push((position, name, bytes.as_slice()));
        }
    }
    // The output does not depend on the order of the options.
    included.sort_unstable();
    let mut out = Vec::new();
    append_module(&mut out, root);
    let count = u32::try_from(included.len()).map_err(|_| "too many standalone libraries")?;
    out.extend_from_slice(&count.to_le_bytes());
    for (_, _, bytes) in included {
        append_module(&mut out, bytes);
    }
    Ok(out)
}

fn take<'a>(input: &mut &'a [u8], count: usize) -> Result<&'a [u8]> {
    if count > input.len() {
        return Err("truncated standalone payload".into());
    }
    let (value, rest) = input.split_at(count);
    *input = rest;
    Ok(value)
}
fn read_module<'a>(input: &mut &'a [u8]) -> Result<&'a [u8]> {
    let len = u64::from_le_bytes(take(input, 8)?.try_into().unwrap());
    let len = usize::try_from(len).map_err(|_| "standalone module too large")?;
    if len == 0 {
        return Err("empty standalone module".into());
    }
    take(input, len)
}

/// Decode exact module boundaries, then validate using the ordinary linker.
pub fn unpack(mut payload: &[u8]) -> Result<(Vec<u8>, Libraries)> {
    let root = read_module(&mut payload)?;
    if binary::read_linking_metadata(root)?.1 {
        return Err("standalone root must be an app".into());
    }
    let count = u32::from_le_bytes(take(&mut payload, 4)?.try_into().unwrap()) as usize;
    if count > payload.len() / 8 {
        return Err("invalid standalone library count".into());
    }
    let mut libs = Vec::new();
    for _ in 0..count {
        let bytes = read_module(&mut payload)?;
        let (_, library, metadata) = binary::read_linking_metadata(bytes)?;
        if !library {
            return Err("standalone dependency must be a library".into());
        }
        let name = metadata
            .identity
            .ok_or("missing standalone library identity")?;
        libs.push((name, bytes.to_vec()));
    }
    if !payload.is_empty() {
        return Err("trailing standalone payload bytes".into());
    }
    linker::Program::check_links(root, &libs)?;
    Ok((root.to_vec(), libs))
}

// Mach-O ad-hoc code signature: one SHA-256 CodeDirectory, no CMS identity.
// This uses the existing SHA-256 dependency and signs the final file bytes.
const MACHO_IDENTIFIER: &[u8] = b"nexa-standalone\0";
const MACHO_HASH_OFFSET: usize = ((20 + 88 + MACHO_IDENTIFIER.len() + 15) & !15) - 20;
const MACHO_PAGE: usize = 4096;

pub fn macho_signature_size(code_limit: u32) -> Result<u32> {
    let slots = u64::from(code_limit).div_ceil(MACHO_PAGE as u64);
    let length = 20 + MACHO_HASH_OFFSET as u64 + slots * 32;
    u32::try_from((length + 15) & !15).map_err(|_| "Mach-O signature too large".into())
}

pub fn macho_signature(code: &[u8], text_offset: u64, text_size: u64) -> Result<Vec<u8>> {
    let limit = u32::try_from(code.len()).map_err(|_| "Mach-O code size overflow")?;
    if text_offset
        .checked_add(text_size)
        .filter(|&end| end <= u64::from(limit))
        .is_none()
    {
        return Err("invalid Mach-O executable segment".into());
    }
    let slots = code.len().div_ceil(MACHO_PAGE);
    let directory_len = MACHO_HASH_OFFSET + slots * 32;
    let mut out = vec![0; macho_signature_size(limit)? as usize];
    let put = |b: &mut [u8], p: usize, n: u32| b[p..p + 4].copy_from_slice(&n.to_be_bytes());
    put(&mut out, 0, 0xfade0cc0); // SuperBlob
    put(&mut out, 4, (20 + directory_len) as u32);
    put(&mut out, 8, 1); // one CodeDirectory, slot zero
    put(&mut out, 16, 20);
    let d = &mut out[20..20 + directory_len];
    for (p, n) in [
        (0, 0xfade0c02),
        (4, directory_len as u32),
        (8, 0x20400),
        (12, 0x20002),
        (16, MACHO_HASH_OFFSET as u32),
        (20, 88),
        (28, slots as u32),
        (32, limit),
    ] {
        put(d, p, n);
    }
    d[36] = 32;
    d[37] = 2;
    d[39] = 12; // SHA-256, 4 KiB code signing pages
    d[64..72].copy_from_slice(&text_offset.to_be_bytes());
    d[72..80].copy_from_slice(&text_size.to_be_bytes());
    d[80..88].copy_from_slice(&1u64.to_be_bytes()); // main executable
    d[88..88 + MACHO_IDENTIFIER.len()].copy_from_slice(MACHO_IDENTIFIER);
    for (i, page) in code.chunks(MACHO_PAGE).enumerate() {
        let p = MACHO_HASH_OFFSET + i * 32;
        d[p..p + 32].copy_from_slice(&Sha256::digest(page));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_checks_target_and_digest() {
        let h = populated_header(1, b"payload").unwrap();
        assert!(validate_header(&h, 1, b"payload").is_ok());
        assert!(validate_header(&h, 2, b"payload").is_err());
        assert!(validate_header(&h, 1, b"payloae").is_err());
        assert!(validate_header(&empty_header(1), 1, b"payload").is_err());
    }
    #[test]
    fn template_features_are_preserved_and_unknown_bits_rejected() {
        let build = BuildFeatures::new(true, false, false, true);
        let mut template = empty_header_for(1, build);
        assert_eq!(template_features(&template, 1).unwrap(), build);
        let header = populated_header_for(1, b"payload", build).unwrap();
        assert_eq!(header[9], build.bits());
        assert!(validate_header(&header, 1, b"payload").is_ok());
        assert!(template_features(&header, 1).is_err());
        template[9] = 128;
        assert!(template_features(&template, 1).is_err());
    }
    #[test]
    fn macho_signature_covers_every_code_page() {
        let mut bytes = vec![3; 4097];
        bytes[4096] = 9;
        let sig = macho_signature(&bytes, 0, 4096).unwrap();
        assert_eq!(sig.len(), macho_signature_size(4097).unwrap() as usize);
        assert_eq!(
            u32::from_be_bytes(sig[0..4].try_into().unwrap()),
            0xfade0cc0
        );
        let directory = &sig[20..];
        let hash_offset = u32::from_be_bytes(directory[16..20].try_into().unwrap()) as usize;
        assert_eq!(
            &directory[hash_offset..hash_offset + 32],
            Sha256::digest(&bytes[..4096]).as_slice()
        );
        assert_eq!(
            &directory[hash_offset + 32..hash_offset + 64],
            Sha256::digest(&bytes[4096..]).as_slice()
        );
    }
    #[test]
    fn truncated_payload_is_rejected() {
        assert!(unpack(&[]).is_err());
        assert!(unpack(&u64::MAX.to_le_bytes()).is_err());
    }
}
