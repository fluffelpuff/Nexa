//! NXBF .libs payload: complete library modules contained in a module, each
//! with a length prefix, in strictly ascending order of their identities.
use super::*;

pub(super) fn encode(libraries: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for (_, bytes) in libraries {
        uint::write_index(&mut out, bytes.len());
        out.try_reserve(bytes.len())
            .map_err(|_| "NXBF library allocation failed")?;
        out.extend_from_slice(bytes);
    }
    decode(&out)?;
    Ok(out)
}

/// Splits the payload and reads the identity of each module. The modules still need
/// full verification.
pub(super) fn decode(payload: &[u8]) -> Result<Vec<(String, &[u8])>> {
    let mut r = Reader::raw(payload);
    let mut out: Vec<(String, &[u8])> = Vec::new();
    while r.pos != payload.len() {
        let len = r.index()?;
        let start = r.pos;
        r.take(len)?;
        let bytes = &payload[start..r.pos];
        let (_, library, metadata) = nxbf::read_linking_metadata(bytes)?;
        if nxbf::decode(bytes)?.sections.contains_key(nxbf::LIBS) {
            return Err("contained library contains libraries itself".into());
        }
        let path = metadata.identity.filter(|_| library);
        let path = path.ok_or("contained module is not a library")?;
        if out.last().is_some_and(|(last, _)| *last >= path) {
            return Err("duplicate or unordered contained library".into());
        }
        out.push((path, bytes));
    }
    if out.is_empty() {
        return Err("empty library section".into());
    }
    Ok(out)
}
