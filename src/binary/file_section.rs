//! NXBF .files payload. Entries have implicit, zero-based file IDs.
//! Access permissions and destination-specific path rules belong to consumers.
use super::{uint, Reader, Result};
use crate::limits::add_size;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FileEntry<'a> {
    pub path: &'a str,
    pub data: &'a [u8],
}

// A container path is relative and slash-separated, not a host filesystem
// path. Runtime/VFS consumers still validate their own destination paths.
fn check_path(path: &str) -> Result<()> {
    if path.contains('\\')
        || path.contains(':')
        || path.contains('\0')
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err("invalid NXBF relative file path".into());
    }
    Ok(())
}

/// Encode files in the supplied order. Identical paths in different usage
/// contexts are allowed; neither names nor contents are used as IDs.
pub(super) fn encode(files: &[FileEntry<'_>]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    uint::write_index(&mut out, files.len());
    for file in files {
        check_path(file.path)?;
        let mut path_len = Vec::new();
        uint::write_index(&mut path_len, file.path.len());
        let mut data_len = Vec::new();
        uint::write_index(&mut data_len, file.data.len());
        let len = add_size(
            add_size(path_len.len(), file.path.len())?,
            add_size(data_len.len(), file.data.len())?,
        )?;
        out.try_reserve(len)
            .map_err(|_| "NXBF file allocation failed")?;
        out.extend_from_slice(&path_len);
        out.extend_from_slice(file.path.as_bytes());
        out.extend_from_slice(&data_len);
        out.extend_from_slice(file.data);
    }
    Ok(out)
}

/// Read precisely one bounded payload. File contents and paths borrow the
/// container bytes, as do the generic NXBF section payloads. Do not allocate
/// from the untrusted file count before validating the entries themselves.
pub(super) fn decode(payload: &[u8]) -> Result<Vec<FileEntry<'_>>> {
    let mut r = Reader::raw(payload);
    let count = uint::read_index(&mut r)?;
    let mut files = Vec::new();
    for _ in 0..count {
        r.charge_node()?;
        let path_len = uint::read_index(&mut r)?;
        let path =
            std::str::from_utf8(r.take(path_len)?).map_err(|_| "invalid NXBF file path UTF-8")?;
        check_path(path)?;
        let len = uint::read_index(&mut r)?;
        let data = r.take(len)?;
        files
            .try_reserve(1)
            .map_err(|_| "NXBF file allocation failed")?;
        files.push(FileEntry { path, data });
    }
    if r.pos != payload.len() {
        return Err("trailing NXBF file section bytes".into());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_roundtrip_and_wire_layout() {
        let files = [FileEntry {
            path: "a",
            data: &[0, 0xff],
        }];
        let bytes = encode(&files).unwrap();
        assert_eq!(bytes, [0x0b, 1, 0x0b, 1, b'a', 0x0b, 2, 0, 0xff]);
        assert_eq!(decode(&bytes).unwrap(), files);
        let empty = encode(&[]).unwrap();
        assert_eq!(empty, [0x0b, 0]);
        assert!(decode(&empty).unwrap().is_empty());
    }

    #[test]
    fn files_preserve_indices_paths_and_original_bytes() {
        let files = [
            FileEntry {
                path: "main.py",
                data: b"print(1)\n",
            },
            FileEntry {
                path: "main.py",
                data: b"print(2)\r\n",
            },
            FileEntry {
                path: "src/Engine.java",
                data: b"class Engine {}",
            },
            FileEntry {
                path: "bilder/Grüße.png",
                data: &[0x89, b'P', b'N', b'G', 0, 0xff],
            },
            FileEntry {
                path: "empty",
                data: &[],
            },
        ];
        let bytes = encode(&files).unwrap();
        let decoded = decode(&bytes).unwrap();
        assert_eq!(decoded, files);
        assert_eq!(decoded[1].data, b"print(2)\r\n");
    }

    #[test]
    fn files_variable_counts_and_lengths_beyond_u16() {
        let path = "ä".repeat(128);
        let data = vec![0x42; 65_536];
        let files = [FileEntry {
            path: &path,
            data: &data,
        }];
        let bytes = encode(&files).unwrap();
        assert_eq!(&bytes[..5], &[0x0b, 1, 0x22, 0, 1]);
        assert_eq!(&bytes[261..266], &[0x23, 0, 0, 1, 0]);
        assert_eq!(decode(&bytes).unwrap(), files);
        let files = vec![
            FileEntry {
                path: "a",
                data: &[]
            };
            65_536
        ];
        let bytes = encode(&files).unwrap();
        assert_eq!(&bytes[..5], &[0x23, 0, 0, 1, 0]);
        assert_eq!(decode(&bytes).unwrap(), files);
        let path = "a".repeat(65_536);
        let files = [FileEntry {
            path: &path,
            data: &[],
        }];
        let bytes = encode(&files).unwrap();
        assert_eq!(&bytes[2..7], &[0x23, 0, 0, 1, 0]);
        assert_eq!(decode(&bytes).unwrap(), files);
    }

    #[test]
    fn files_reject_invalid_relative_paths() {
        for path in [
            "", "/a", "a/", "a//b", "./a", "a/../b", "a\\b", "C:/a", "a\0b",
        ] {
            assert!(encode(&[FileEntry { path, data: &[] }]).is_err());
            let mut bytes = vec![0x0b, 1];
            uint::write_index(&mut bytes, path.len());
            bytes.extend_from_slice(path.as_bytes());
            bytes.extend([0x0b, 0]);
            assert!(decode(&bytes).is_err());
        }
        assert!(decode(&[0x0b, 1, 0x0b, 1, 0xff, 0x0b, 0]).is_err());
    }

    #[test]
    fn files_reject_malformed_counts_lengths_and_trailing_bytes() {
        let bytes = encode(&[FileEntry {
            path: "a",
            data: b"abc",
        }])
        .unwrap();
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end]).is_err());
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(decode(&trailing).is_err());
        assert!(decode(&[0x22, 0, 0]).is_err()); // nonminimal count
        assert!(decode(&[0x0b, 1, 0x22, 1, 0, b'a', 0x0b, 0]).is_err());
        assert!(decode(&[0x0b, 1, 0x0b, 1, b'a', 0x22, 0, 0]).is_err());
        let mut oversized = vec![0x0b, 1, 0x0b, 1, b'a', 0x27];
        oversized.extend([0; 63]);
        oversized.push(1);
        assert!(decode(&oversized).is_err());
        let mut count = Vec::new();
        uint::write_index(&mut count, usize::MAX);
        assert!(decode(&count).is_err());
    }

    #[test]
    fn files_payload_in_named_container() {
        use super::super::nxbf;
        let files = [FileEntry {
            path: "asset.bin",
            data: &[0, 1, 2],
        }];
        let payload = encode(&files).unwrap();
        for library in [false, true] {
            let bytes = nxbf::encode(
                nxbf::Header {
                    jit: false,
                    library,
                    has_ui: false,
                },
                &[nxbf::Section {
                    name: nxbf::FILES,
                    required: true,
                    payload: &payload,
                }],
            )
            .unwrap();
            let container = nxbf::decode(&bytes).unwrap();
            assert_eq!(
                decode(container.sections[nxbf::FILES].payload).unwrap(),
                files
            );
        }
    }
}
