//! Dynamic data section of a program file: chunks with 16-bit IDs that the
//! program reads with `HasChunk`/`ReadChunk` and a host may rewrite.
//!
//! `.dynsize` holds the maximal payload size and is part of the program. It is
//! written once by the compiler. `.dyndata` is always the last section of the
//! file; its payload is the only part of a program file that changes after
//! compilation. Payload: an 8-byte FNV-1a 64 checksum of the rest, the chunk
//! count, then per chunk its ID (u16 LE), length and bytes, IDs ascending.
//! A damaged payload does not stop a program from starting; reading reports it.
use super::{nxbf, uint, Reader, Result};
use std::collections::BTreeMap;

/// Name of the section holding the maximal payload size.
pub const SIZE: &str = ".dynsize";
/// Name of the last section, holding the chunks.
pub const DATA: &str = ".dyndata";
/// Largest size a program may reserve, in bytes.
pub const MAX_SIZE: u64 = 65536;

/// Chunks of a program's dynamic data section held in memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynamicData {
    capacity: u64,
    /// `None` when the stored payload is damaged.
    chunks: Option<BTreeMap<u16, Vec<u8>>>,
}

impl DynamicData {
    /// The maximal payload size fixed at compile time.
    pub fn capacity(&self) -> u64 {
        self.capacity
    }

    /// Whether the stored payload was damaged.
    pub fn corrupted(&self) -> bool {
        self.chunks.is_none()
    }

    /// Whether chunk `id` exists. Returns false for an ID outside 0–65535 and
    /// for a damaged section.
    pub fn has(&self, id: i64) -> bool {
        let Ok(id) = u16::try_from(id) else {
            return false;
        };
        self.chunks.as_ref().is_some_and(|c| c.contains_key(&id))
    }

    /// The bytes of chunk `id`. Errors name an ID out of range, a damaged
    /// section and a missing chunk differently.
    pub fn read(&self, id: i64) -> Result<&[u8]> {
        let id = chunk_id(id)?;
        let chunks = self.chunks.as_ref().ok_or(CORRUPTED)?;
        chunks
            .get(&id)
            .map(Vec::as_slice)
            .ok_or_else(|| format!("no chunk with id {id}"))
    }

    /// Creates or replaces chunk `id`. A damaged section starts out empty. If
    /// the payload would exceed the capacity nothing changes.
    pub fn write(&mut self, id: i64, data: &[u8]) -> Result<()> {
        let id = chunk_id(id)?;
        let mut chunks = self.chunks.clone().unwrap_or_default();
        chunks.insert(id, data.to_vec());
        self.replace(chunks)
    }

    /// Removes chunk `id`, which frees its ID.
    pub fn delete(&mut self, id: i64) -> Result<()> {
        let id = chunk_id(id)?;
        let mut chunks = self.chunks.clone().ok_or(CORRUPTED)?;
        chunks
            .remove(&id)
            .ok_or_else(|| format!("no chunk with id {id}"))?;
        self.replace(chunks)
    }

    fn replace(&mut self, chunks: BTreeMap<u16, Vec<u8>>) -> Result<()> {
        let size = encode_payload(&chunks).len() as u64;
        if size > self.capacity {
            return Err(format!(
                "dynamic data needs {size} bytes, the program reserves {}",
                self.capacity
            ));
        }
        self.chunks = Some(chunks);
        Ok(())
    }

    /// The `.dyndata` payload of the current chunks; a damaged section is written empty.
    pub fn payload(&self) -> Vec<u8> {
        encode_payload(self.chunks.as_ref().unwrap_or(&BTreeMap::new()))
    }
}

/// Operand and result types of `HasChunk` and `ReadChunk`.
pub fn signature(read: bool) -> crate::Signature {
    use crate::Type;
    use std::sync::Arc;
    crate::Signature {
        args: vec![Type::Int],
        result: Some(if read {
            Type::Tuple(vec![Type::Slice(Arc::new(Type::Byte)), Type::Error].into())
        } else {
            Type::Bool
        }),
    }
}

const CORRUPTED: &str = "dynamic data section is corrupted";

fn chunk_id(id: i64) -> Result<u16> {
    u16::try_from(id).map_err(|_| format!("chunk id {id} is outside 0 to 65535"))
}

fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, b| {
        (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn encode_payload(chunks: &BTreeMap<u16, Vec<u8>>) -> Vec<u8> {
    let mut body = Vec::new();
    uint::write_index(&mut body, chunks.len());
    for (id, data) in chunks {
        body.extend_from_slice(&id.to_le_bytes());
        uint::write_index(&mut body, data.len());
        body.extend_from_slice(data);
    }
    let mut out = checksum(&body).to_le_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

fn decode_payload(payload: &[u8]) -> Option<BTreeMap<u16, Vec<u8>>> {
    let (sum, body) = payload.split_at_checked(8)?;
    if u64::from_le_bytes(sum.try_into().ok()?) != checksum(body) {
        return None;
    }
    let mut r = Reader::raw(body);
    let count = uint::read_index(&mut r).ok()?;
    let mut chunks = BTreeMap::new();
    let mut last = None;
    for _ in 0..count {
        let id = u16::from_le_bytes(r.take(2).ok()?.try_into().ok()?);
        if last.is_some_and(|l| l >= id) {
            return None;
        }
        last = Some(id);
        let len = uint::read_index(&mut r).ok()?;
        chunks.insert(id, r.take(len).ok()?.to_vec());
    }
    (r.pos == body.len()).then_some(chunks)
}

/// Position of the `.dyndata` section header in `bytes`, if the file has one.
fn data_start(bytes: &[u8], container: &nxbf::Container<'_>) -> Option<usize> {
    let section = container.sections.get(DATA)?;
    let offset = section.payload.as_ptr() as usize - bytes.as_ptr() as usize;
    let mut header = Vec::new();
    uint::write_index(&mut header, DATA.len());
    Some(offset - header.len() - DATA.len() - 1)
}

fn capacity(container: &nxbf::Container<'_>) -> Result<Option<u64>> {
    let Some(section) = container.sections.get(SIZE) else {
        return Ok(None);
    };
    let mut r = Reader::raw(section.payload);
    let size = uint::read(&mut r).map_err(|_| "invalid .dynsize section")?;
    if r.pos != section.payload.len() || !(1..=MAX_SIZE).contains(&size) {
        return Err("invalid .dynsize section".into());
    }
    Ok(Some(size))
}

/// The dynamic data section of program file `bytes`, or `None` if the program
/// has none. Only an invalid `.dynsize` is an error; damaged chunks are reported
/// by [`DynamicData::corrupted`].
pub fn read(bytes: &[u8]) -> Result<Option<DynamicData>> {
    let container = nxbf::decode(bytes)?;
    let Some(capacity) = capacity(&container)? else {
        if container.sections.contains_key(DATA) {
            return Err(".dyndata section without .dynsize".into());
        }
        return Ok(None);
    };
    let chunks = container.sections.get(DATA).and_then(|section| {
        let mut r = Reader::raw(section.payload);
        let len = uint::read_index(&mut r).ok()?;
        let payload = &section.payload[r.pos..];
        (payload.len() == len && len as u64 <= capacity)
            .then(|| decode_payload(payload))
            .flatten()
    });
    Ok(Some(DynamicData { capacity, chunks }))
}

/// Adds an empty dynamic data section of `capacity` bytes to the program file `bytes`.
pub fn enable(bytes: &[u8], capacity: u64) -> Result<Vec<u8>> {
    if !(1..=MAX_SIZE).contains(&capacity) {
        return Err(format!(
            "the dynamic data size must be between 1 and {MAX_SIZE} bytes"
        ));
    }
    let container = nxbf::decode(bytes)?;
    if container.header.library {
        return Err("only programs can have a dynamic data section".into());
    }
    if container.sections.contains_key(SIZE) || container.sections.contains_key(DATA) {
        return Err("the program already has a dynamic data section".into());
    }
    let mut size = Vec::new();
    uint::write(&mut size, capacity);
    let mut out = bytes.to_vec();
    append_section(&mut out, SIZE, true, &size);
    append_section(&mut out, DATA, false, &encode_payload(&BTreeMap::new()));
    Ok(out)
}

/// Program file `bytes` with `data` as its `.dyndata` section. The rest of the
/// file stays byte for byte the same.
pub fn replace(bytes: &[u8], data: &DynamicData) -> Result<Vec<u8>> {
    let container = nxbf::decode(bytes)?;
    if capacity(&container)? != Some(data.capacity) {
        return Err("the program file has a different dynamic data section".into());
    }
    let start = data_start(bytes, &container).unwrap_or(bytes.len());
    let mut out = bytes[..start].to_vec();
    append_section(&mut out, DATA, false, &data.payload());
    Ok(out)
}

fn append_section(out: &mut Vec<u8>, name: &str, required: bool, payload: &[u8]) {
    uint::write_index(out, name.len());
    out.extend_from_slice(name.as_bytes());
    out.push(if required { nxbf::REQUIRED } else { 0 });
    uint::write_index(out, payload.len());
    out.extend_from_slice(payload);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program() -> Vec<u8> {
        nxbf::encode(
            nxbf::Header {
                jit: false,
                library: false,
                has_ui: false,
            },
            &[],
        )
        .unwrap()
    }

    #[test]
    fn chunks_round_trip_and_rewrite_only_the_last_section() {
        let file = enable(&program(), 64).unwrap();
        let mut data = read(&file).unwrap().unwrap();
        assert_eq!(data.capacity(), 64);
        assert!(!data.has(1));
        data.write(1, b"abc").unwrap();
        data.write(0, b"").unwrap();
        let changed = replace(&file, &data).unwrap();
        let prefix = file.len() - data_payload_len(&file);
        assert_eq!(changed[..prefix], file[..prefix]);
        let again = read(&changed).unwrap().unwrap();
        assert_eq!(again.read(1).unwrap(), b"abc");
        assert!(again.has(0) && !again.has(2) && !again.has(-1) && !again.has(70000));
        assert_eq!(again.read(2).unwrap_err(), "no chunk with id 2");
        assert_eq!(
            again.read(65536).unwrap_err(),
            "chunk id 65536 is outside 0 to 65535"
        );
        let mut smaller = again.clone();
        smaller.delete(1).unwrap();
        assert!(smaller.delete(1).is_err());
        assert!(!smaller.has(1));
    }

    fn data_payload_len(file: &[u8]) -> usize {
        let container = nxbf::decode(file).unwrap();
        file.len() - data_start(file, &container).unwrap()
    }

    #[test]
    fn too_large_content_keeps_the_old_chunk() {
        let mut data = read(&enable(&program(), 32).unwrap()).unwrap().unwrap();
        data.write(7, b"old").unwrap();
        let error = data.write(7, &[0; 40]).unwrap_err();
        assert!(error.contains("reserves 32"), "{error}");
        assert_eq!(data.read(7).unwrap(), b"old");
    }

    #[test]
    fn damaged_chunks_do_not_stop_reading_the_program() {
        let mut file = enable(&program(), 64).unwrap();
        let mut data = read(&file).unwrap().unwrap();
        data.write(3, b"xyz").unwrap();
        file = replace(&file, &data).unwrap();
        let last = file.len() - 1;
        file[last] ^= 0xff;
        let damaged = read(&file).unwrap().unwrap();
        assert!(damaged.corrupted());
        assert!(!damaged.has(3));
        assert_eq!(damaged.read(3).unwrap_err(), CORRUPTED);
        file.truncate(last - 2);
        assert!(read(&file).unwrap().unwrap().corrupted());
        nxbf::decode(&file).unwrap();
        let mut fresh = damaged.clone();
        fresh.write(1, b"new").unwrap();
        assert_eq!(fresh.read(1).unwrap(), b"new");
    }

    #[test]
    fn sizes_and_programs_are_checked() {
        assert!(enable(&program(), 0).is_err());
        assert!(enable(&program(), MAX_SIZE + 1).is_err());
        let file = enable(&program(), MAX_SIZE).unwrap();
        assert!(enable(&file, 8).is_err());
        assert_eq!(read(&program()).unwrap(), None);
        let library = nxbf::encode(
            nxbf::Header {
                jit: false,
                library: true,
                has_ui: false,
            },
            &[],
        )
        .unwrap();
        assert!(enable(&library, 8).is_err());
    }
}
