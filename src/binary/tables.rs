//! NXBC: file-local symbol, type and signature tables.
//! Raw type/value and host codecs remain independent of these tables.
use super::{Id, Reader, Result, Type, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::uint::{read_index, write_index};

pub(super) const TYPE_TABLE_REF: u8 = 0x28;
// Bound repeated type/signature expansion before allocating decoded descriptors.
pub(super) use crate::limits::NXBC_TABLE_EXPANSION_BUDGET as MAX_TABLE_EXPANSION;

pub(super) fn inline_type(tag: u8) -> bool {
    matches!(tag, 1..=3 | 9 | 11..=12 | 16..=17 | 20..=33)
}

// Reuse the established symbol hash, with a separate domain for each entry
// category. Hex is the canonical, unambiguous representation of arbitrary bytes.
fn entry_hash(domain: &str, bytes: &[u8]) -> Id {
    let mut key = String::new();
    for b in bytes {
        write!(&mut key, "{b:02x}").expect("writing to String");
    }
    Id::symbol(domain, &key)
}

const TYPE_DOMAIN: &str = "nxbc/type";
const SIGNATURE_DOMAIN: &str = "nxbc/signature";

pub(super) struct Entries {
    domain: &'static str,
    values: Vec<(Id, Vec<u8>)>,
    by_hash: BTreeMap<Id, Vec<usize>>,
}
impl Entries {
    fn new(domain: &'static str) -> Self {
        Self {
            domain,
            values: Vec::new(),
            by_hash: BTreeMap::new(),
        }
    }

    pub(super) fn intern(&mut self, bytes: Vec<u8>) -> (usize, bool) {
        let hash = entry_hash(self.domain, &bytes);
        let bucket = self.by_hash.entry(hash).or_default();
        // A hash collision never merges different type/contract descriptors.
        for &index in bucket.iter() {
            if self.values[index].1 == bytes {
                return (index, false);
            }
        }
        let index = self.values.len();
        self.values.push((hash, bytes));
        bucket.push(index);
        (index, true)
    }

    fn encode(self, out: &mut Vec<u8>) {
        write_index(out, self.values.len());
        for (hash, bytes) in self.values {
            out.extend_from_slice(&hash.bytes());
            write_index(out, bytes.len());
            out.extend_from_slice(&bytes);
        }
    }
}

pub(super) struct WriteTables {
    pub(super) variable_counts: bool,
    pub(super) resource_values: Vec<(usize, Value)>,
    symbols: Vec<Id>,
    symbol_indices: BTreeMap<Id, usize>,
    pub(super) types: Entries,
    pub(super) signatures: Entries,
    pub(super) expanded: usize,
}
impl WriteTables {
    pub(super) fn new_nxbf() -> Self {
        Self {
            variable_counts: true,
            resource_values: Vec::new(),
            symbols: Vec::new(),
            symbol_indices: BTreeMap::new(),
            types: Entries::new(TYPE_DOMAIN),
            signatures: Entries::new(SIGNATURE_DOMAIN),
            expanded: 0,
        }
    }

    pub(super) fn symbol(&mut self, id: Id) -> usize {
        if let Some(&index) = self.symbol_indices.get(&id) {
            return index;
        }
        let index = self.symbols.len();
        self.symbols.push(id);
        self.symbol_indices.insert(id, index);
        index
    }

    pub(super) fn charge(&mut self, bytes: usize) {
        self.expanded = self.expanded.saturating_add(bytes);
    }

    pub(super) fn encode(self) -> Vec<u8> {
        let mut out = Vec::new();
        write_index(&mut out, self.symbols.len());
        for id in self.symbols {
            out.extend_from_slice(&id.bytes());
        }
        self.types.encode(&mut out);
        self.signatures.encode(&mut out);
        out
    }
}

#[derive(Clone)]
pub(super) struct ReadTables<'a> {
    pub(super) variable_counts: bool,
    pub(super) resource_values: BTreeMap<usize, Value>,
    pub(super) symbols: Vec<Id>,
    pub(super) types: Vec<&'a [u8]>,
    pub(super) signatures: Vec<&'a [u8]>,
}

pub(super) fn decode_type(bytes: &[u8]) -> Result<Type> {
    let mut r = Reader::raw(bytes);
    let tag = r.byte()?;
    let ty = r.ty_tag(tag)?;
    if r.pos != bytes.len() {
        return Err("trailing type table bytes".into());
    }
    // Generic export templates use the existing reserved field markers and
    // must not be validated as concrete runtime types. Concrete use sites
    // still apply Type::validate, just as in the original decoder.
    if crate::type_exports::is_template(&ty) {
        crate::type_exports::validate_template(&ty)?;
    } else {
        ty.validate()?;
    }
    Ok(ty)
}

fn read_entries<'a>(r: &mut Reader<'a>, domain: &str) -> Result<Vec<&'a [u8]>> {
    let n = read_index(r)?;
    if n > (r.bytes.len() - r.pos) / 19 {
        return Err("truncated table entries".into());
    }
    let mut result = Vec::new();
    let mut seen: BTreeMap<Id, Vec<&[u8]>> = BTreeMap::new();
    for _ in 0..n {
        let hash = r.raw_id()?;
        let len = read_index(r)?;
        if len == 0 {
            return Err("empty table descriptor".into());
        }
        let bytes = r.take(len)?;
        if entry_hash(domain, bytes) != hash {
            return Err("invalid table entry hash".into());
        }
        let bucket = seen.entry(hash).or_default();
        if bucket.contains(&bytes) {
            return Err("duplicate table descriptor".into());
        }
        bucket.push(bytes);
        result.push(bytes);
    }
    Ok(result)
}

pub(super) fn decode(bytes: &[u8]) -> Result<ReadTables<'_>> {
    let mut r = Reader::raw(bytes);
    let n = read_index(&mut r)?;
    if n > (bytes.len() - r.pos) / 16 {
        return Err("truncated symbol table".into());
    }
    let mut symbols = Vec::new();
    let mut seen = BTreeSet::new();
    for _ in 0..n {
        let id = r.raw_id()?;
        if !seen.insert(id) {
            return Err("duplicate symbol table entry".into());
        }
        symbols.push(id);
    }
    let types = read_entries(&mut r, TYPE_DOMAIN)?;
    for bytes in &types {
        if bytes.len() < 2 {
            return Err("noncanonical scalar table entry".into());
        }
        decode_type(bytes)?;
    }
    let signatures = read_entries(&mut r, SIGNATURE_DOMAIN)?;
    if r.pos != bytes.len() {
        return Err("trailing NXBC table bytes".into());
    }
    Ok(ReadTables {
        variable_counts: true,
        resource_values: BTreeMap::new(),
        symbols,
        types,
        signatures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_indices_and_platform_overflow() {
        for (index, expected) in [
            (0usize, vec![0x0b, 0]),
            (255, vec![0x0b, 255]),
            (256, vec![0x22, 0, 1]),
            (65535, vec![0x22, 255, 255]),
            (65536, vec![0x23, 0, 0, 1, 0]),
        ] {
            let mut out = Vec::new();
            write_index(&mut out, index);
            assert_eq!(out, expected);
            assert_eq!(read_index(&mut Reader::raw(&out)).unwrap(), index);
            for i in 0..out.len() {
                assert!(read_index(&mut Reader::raw(&out[..i])).is_err());
            }
        }
        assert!(read_index(&mut Reader::raw(&[0x22, 1, 0])).is_err());
        assert!(read_index(&mut Reader::raw(&[0xff, 1])).is_err());
        for (tag, width) in [(0x25, 16), (0x26, 32), (0x27, 64)] {
            let mut bytes = vec![0; width + 1];
            bytes[0] = tag;
            bytes[width] = 1;
            assert!(read_index(&mut Reader::raw(&bytes)).is_err());
        }
    }

    #[test]
    fn table_deduplication_and_corruption() {
        let mut tables = WriteTables::new_nxbf();
        let id = Id::new(1).unwrap();
        assert_eq!(tables.symbol(id), 0);
        assert_eq!(tables.symbol(id), 0);
        assert_eq!(tables.types.intern(vec![5, 11]), (0, true));
        assert_eq!(tables.types.intern(vec![5, 11]), (0, false));
        assert_eq!(tables.types.intern(vec![5, 1]), (1, true));
        let bytes = tables.encode();
        let decoded = decode(&bytes).unwrap();
        assert_eq!(decoded.symbols, vec![id]);
        assert_eq!(decoded.types, vec![&[5, 11][..], &[5, 1][..]]);
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end]).is_err());
        }
        let mut bad = bytes.clone();
        bad[20] ^= 1; // first type hash, following symbol table and type count
        assert!(decode(&bad).is_err());
    }
}
