//! Handle-relative operations for restricted native shares on Windows. As in the
//! Unix variant, every path part is opened relative to the already opened parent
//! (`NtCreateFile` with a root directory) and no reparse point (symbolic link,
//! junction, mount point) is followed: such entries are refused. Directories on
//! the way stay open without delete sharing, so they cannot be renamed or replaced
//! while an operation runs. No guest path reaches the Win32 path parser.
#![allow(unsafe_code)]
use super::*;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    mem::{offset_of, size_of},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    path::{Component, Path, Prefix},
    ptr::{null, null_mut},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            NtCreateFile, FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
            FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
        },
    },
    Win32::{
        Foundation::{
            RtlNtStatusToDosError, ERROR_NO_MORE_FILES, HANDLE, OBJ_CASE_INSENSITIVE,
            UNICODE_STRING,
        },
        Storage::FileSystem::{
            FileDispositionInfo, FileFullDirectoryInfo, FileFullDirectoryRestartInfo,
            FileRenameInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
            SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE, FILE_APPEND_DATA,
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_DISPOSITION_INFO, FILE_FULL_DIR_INFO, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
            FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, SYNCHRONIZE,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};

pub(super) struct RestrictedNative {
    root: OwnedHandle,
    file: Option<Vec<u16>>,
}

/// Sharing for handles that keep an entry in place: others may read and write it,
/// but not rename or delete it while the handle is open.
const PINNED: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;
const ANY: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
const DIRECTORY: u32 = FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES;

fn last_error() -> String {
    std::io::Error::last_os_error().to_string()
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn raw(h: &OwnedHandle) -> HANDLE {
    h.as_raw_handle() as HANDLE
}

/// Opens `name` relative to `parent` (or the NT path `name` without a parent),
/// never following a reparse point.
fn nt_open(
    parent: Option<&OwnedHandle>,
    name: &[u16],
    access: u32,
    disposition: u32,
    options: u32,
    share: u32,
) -> std::result::Result<OwnedHandle, std::io::Error> {
    let bytes = u16::try_from(name.len() * 2).map_err(|_| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "native path too long")
    })?;
    let unicode = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: name.as_ptr() as *mut u16,
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.map_or(null_mut(), raw),
        ObjectName: &unicode,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: null(),
        SecurityQualityOfService: null(),
    };
    let mut handle: HANDLE = null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access | SYNCHRONIZE,
            &attributes,
            &mut status_block,
            null(),
            FILE_ATTRIBUTE_NORMAL,
            share,
            disposition,
            options | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    };
    if status < 0 {
        let code = unsafe { RtlNtStatusToDosError(status) };
        return Err(std::io::Error::from_raw_os_error(code as i32));
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle as RawHandle) })
}
fn open(
    parent: Option<&OwnedHandle>,
    name: &[u16],
    access: u32,
    disposition: u32,
    options: u32,
    share: u32,
) -> Result<OwnedHandle> {
    nt_open(parent, name, access, disposition, options, share).map_err(|e| e.to_string())
}

/// What the filesystem functions need to know about an opened entry.
struct Meta {
    dir: bool,
    size: u64,
    modified_ms: i64,
    volume: u32,
    index: u64,
}
fn meta(h: &OwnedHandle) -> Result<Meta> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(raw(h), &mut info) } == 0 {
        return Err(last_error());
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("restricted filesystem refuses symlinks and special files".into());
    }
    let dir = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    if !dir && info.nNumberOfLinks != 1 {
        return Err("restricted filesystem refuses multiply linked files".into());
    }
    let written = (u64::from(info.ftLastWriteTime.dwHighDateTime) << 32)
        | u64::from(info.ftLastWriteTime.dwLowDateTime);
    Ok(Meta {
        dir,
        size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
        // 100 ns steps since 1601 to milliseconds since 1970.
        modified_ms: (written / 10_000) as i64 - 11_644_473_600_000,
        volume: info.dwVolumeSerialNumber,
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    })
}
fn stat(parent: &OwnedHandle, name: &[u16]) -> Result<Option<Meta>> {
    match nt_open(Some(parent), name, FILE_READ_ATTRIBUTES, FILE_OPEN, 0, ANY) {
        Ok(h) => meta(&h).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
fn directory(parent: &OwnedHandle, name: &[u16]) -> Result<OwnedHandle> {
    let h = open(
        Some(parent),
        name,
        DIRECTORY,
        FILE_OPEN,
        FILE_DIRECTORY_FILE,
        PINNED,
    )?;
    if !meta(&h)?.dir {
        return Err("not a directory".into());
    }
    Ok(h)
}
fn regular(parent: &OwnedHandle, name: &[u16], access: u32, create: bool) -> Result<File> {
    let disposition = match stat(parent, name)? {
        Some(m) if !m.dir => FILE_OPEN,
        Some(_) => return Err("not a regular file".into()),
        None if create => FILE_CREATE,
        None => return Err("file not found".into()),
    };
    let h = open(
        Some(parent),
        name,
        access | FILE_READ_ATTRIBUTES,
        disposition,
        FILE_NON_DIRECTORY_FILE,
        PINNED,
    )?;
    if meta(&h)?.dir {
        return Err("restricted filesystem refuses nonregular or multiply linked files".into());
    }
    Ok(File::from(h))
}
/// Deletes the entry behind `h`, which was opened with `DELETE` access.
fn delete(h: &OwnedHandle) -> Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            raw(h),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(last_error());
    }
    Ok(())
}
fn rename(source: &OwnedHandle, parent: &OwnedHandle, name: &[u16]) -> Result<()> {
    let offset = offset_of!(FILE_RENAME_INFO, FileName);
    let total = offset + (name.len() + 1) * 2;
    let mut buffer = vec![0u64; total.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).Anonymous.ReplaceIfExists = true;
        (*info).RootDirectory = raw(parent);
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            buffer.as_mut_ptr().cast::<u8>().add(offset).cast::<u16>(),
            name.len(),
        );
    }
    if unsafe {
        SetFileInformationByHandle(
            raw(source),
            FileRenameInfo,
            buffer.as_ptr().cast(),
            total as u32,
        )
    } == 0
    {
        return Err(last_error());
    }
    Ok(())
}
fn read_directory(dir: OwnedHandle) -> Result<Value> {
    let mut names = BTreeSet::new();
    let mut buffer = vec![0u64; 8192];
    let mut class = FileFullDirectoryRestartInfo;
    loop {
        if unsafe {
            GetFileInformationByHandleEx(
                raw(&dir),
                class,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
            )
        } == 0
        {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                break;
            }
            return Err(e.to_string());
        }
        class = FileFullDirectoryInfo;
        let base = buffer.as_ptr().cast::<u8>();
        let mut at = 0usize;
        loop {
            let entry = unsafe { &*base.add(at).cast::<FILE_FULL_DIR_INFO>() };
            let length = entry.FileNameLength as usize / 2;
            let chars = unsafe {
                std::slice::from_raw_parts(
                    base.add(at + offset_of!(FILE_FULL_DIR_INFO, FileName))
                        .cast::<u16>(),
                    length,
                )
            };
            let name = String::from_utf16(chars).map_err(|_| "non-UTF16 filename")?;
            if name != "." && name != ".." {
                names.insert(name);
            }
            if entry.NextEntryOffset == 0 {
                break;
            }
            at += entry.NextEntryOffset as usize;
        }
    }
    listing(names)
}
/// A path part a guest may name: no separators, streams, wildcards or names that
/// Windows would change by dropping trailing dots and spaces.
fn part(s: &str) -> Result<Vec<u16>> {
    if s.is_empty()
        || s == "."
        || s == ".."
        || s.ends_with(['.', ' '])
        || s.chars()
            .any(|c| c < ' ' || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err("invalid provider path".into());
    }
    Ok(wide(s))
}
impl RestrictedNative {
    pub(super) fn new(path: &Path, file: bool) -> Result<Self> {
        // The host chooses the actual grant; resolve any host-selected alias once,
        // then open the chain part by part without following reparse points.
        let path = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
        let name = if file {
            Some(part(
                path.file_name()
                    .and_then(|n| n.to_str())
                    .ok_or("invalid file share")?,
            )?)
        } else {
            None
        };
        let base = if file {
            path.parent().ok_or("invalid file share parent")?
        } else {
            &path
        };
        let mut components = base.components();
        let volume = match components.next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::VerbatimDisk(drive) => format!("\\??\\{}:\\", drive as char),
                Prefix::VerbatimUNC(server, share) => format!(
                    "\\??\\UNC\\{}\\{}\\",
                    server.to_str().ok_or("invalid native grant path")?,
                    share.to_str().ok_or("invalid native grant path")?
                ),
                Prefix::Verbatim(volume) => format!(
                    "\\??\\{}\\",
                    volume.to_str().ok_or("invalid native grant path")?
                ),
                _ => return Err("invalid native grant path".into()),
            },
            _ => return Err("invalid native grant path".into()),
        };
        let mut root = open(
            None,
            &wide(&volume),
            DIRECTORY,
            FILE_OPEN,
            FILE_DIRECTORY_FILE,
            ANY,
        )?;
        for component in components {
            match component {
                Component::RootDir => {}
                Component::Normal(p) => {
                    root = directory(
                        &root,
                        &part(p.to_str().ok_or("invalid native grant path")?)?,
                    )?;
                }
                _ => return Err("invalid native grant path".into()),
            }
        }
        if let Some(name) = &name {
            if stat(&root, name)?.is_none_or(|m| m.dir) {
                return Err("not a regular file share".into());
            }
        }
        Ok(Self { root, file: name })
    }
    fn resolve(&self, path: &str) -> Result<(OwnedHandle, Vec<u16>)> {
        let root = self.root.try_clone().map_err(|e| e.to_string())?;
        if let Some(name) = &self.file {
            if !path.is_empty() {
                return Err("invalid single-file path".into());
            }
            return Ok((root, name.clone()));
        }
        if path.is_empty() {
            // An empty name relative to a directory opens that directory.
            return Ok((root, Vec::new()));
        }
        let mut parent = root;
        let mut parts = path.split('/').peekable();
        while let Some(p) = parts.next() {
            let name = part(p)?;
            if parts.peek().is_none() {
                return Ok((parent, name));
            }
            parent = directory(&parent, &name)?;
        }
        Err("invalid provider path".into())
    }
    pub(super) fn call(&self, op: FsOp, a: &[Value]) -> Result<Value> {
        let path = text(&a[0])?;
        let (parent, name) = self.resolve(path)?;
        let ioerr = |e: std::io::Error| e.to_string();
        match op {
            ReadFile | ReadFileRange => {
                let mut f = regular(&parent, &name, FILE_GENERIC_READ, false)?;
                let limit = if op == ReadFileRange {
                    f.seek(SeekFrom::Start(integer(&a[1])?)).map_err(ioerr)?;
                    count(integer(&a[2])?)?.min(readable())
                } else {
                    readable()
                };
                let mut b = vec![];
                f.take(limit as u64).read_to_end(&mut b).map_err(ioerr)?;
                byte_value(&b)
            }
            WriteFile => {
                let mut f = regular(&parent, &name, FILE_GENERIC_WRITE, true)?;
                f.set_len(0).map_err(ioerr)?;
                f.write_all(&bytes(&a[1])?).map_err(ioerr)?;
                ok()
            }
            WriteFileRange => {
                let mut f = regular(&parent, &name, FILE_GENERIC_WRITE, true)?;
                f.seek(SeekFrom::Start(integer(&a[2])?)).map_err(ioerr)?;
                f.write_all(&bytes(&a[1])?).map_err(ioerr)?;
                ok()
            }
            AppendFile => {
                // Without FILE_WRITE_DATA every write goes to the end of the file.
                regular(&parent, &name, FILE_APPEND_DATA, true)?
                    .write_all(&bytes(&a[1])?)
                    .map_err(ioerr)?;
                ok()
            }
            TruncateFile => {
                regular(&parent, &name, FILE_GENERIC_WRITE, false)?
                    .set_len(integer(&a[1])?)
                    .map_err(ioerr)?;
                ok()
            }
            CreateFile => {
                if stat(&parent, &name)?.is_some() {
                    return Err("file already exists".into());
                }
                let _ = open(
                    Some(&parent),
                    &name,
                    FILE_GENERIC_WRITE,
                    FILE_CREATE,
                    FILE_NON_DIRECTORY_FILE,
                    PINNED,
                )?;
                ok()
            }
            RemoveFile | RemoveDirectory => {
                let dir = op == RemoveDirectory;
                if stat(&parent, &name)?.is_none_or(|m| m.dir != dir) {
                    return Err(if dir {
                        "not a directory"
                    } else {
                        "not a regular file"
                    }
                    .into());
                }
                let h = open(
                    Some(&parent),
                    &name,
                    DELETE | FILE_READ_ATTRIBUTES,
                    FILE_OPEN,
                    if dir {
                        FILE_DIRECTORY_FILE
                    } else {
                        FILE_NON_DIRECTORY_FILE
                    },
                    ANY,
                )?;
                if meta(&h)?.dir != dir {
                    return Err("filesystem entry changed".into());
                }
                delete(&h)?;
                ok()
            }
            CopyFile => {
                let dst = text(&a[1])?;
                if dst == path {
                    return Err("identical filesystem source and destination".into());
                }
                let (dp, dn) = self.resolve(dst)?;
                let mut src = regular(&parent, &name, FILE_GENERIC_READ, false)?;
                let mut dest = regular(&dp, &dn, FILE_GENERIC_WRITE, true)?;
                let sm = meta(&OwnedHandle::from(src.try_clone().map_err(ioerr)?))?;
                let dm = meta(&OwnedHandle::from(dest.try_clone().map_err(ioerr)?))?;
                if sm.volume == dm.volume && sm.index == dm.index {
                    return Err("identical filesystem source and destination".into());
                }
                dest.set_len(0).map_err(ioerr)?;
                std::io::copy(&mut src, &mut dest).map_err(ioerr)?;
                ok()
            }
            Rename => {
                let (dp, dn) = self.resolve(text(&a[1])?)?;
                stat(&parent, &name)?.ok_or("source not found")?;
                let _ = stat(&dp, &dn)?;
                let source = open(
                    Some(&parent),
                    &name,
                    DELETE | FILE_READ_ATTRIBUTES,
                    FILE_OPEN,
                    0,
                    ANY,
                )?;
                meta(&source)?;
                rename(&source, &dp, &dn)?;
                ok()
            }
            Exists | IsFile | IsDirectory => {
                let m = stat(&parent, &name)?;
                Ok(Value::Bool(m.is_some_and(|m| match op {
                    Exists => true,
                    IsFile => !m.dir,
                    _ => m.dir,
                })))
            }
            FileSize => {
                let m = stat(&parent, &name)?.ok_or("file not found")?;
                if m.dir {
                    return Err("not a regular file".into());
                }
                size(m.size)
            }
            FileInfo => {
                let m = stat(&parent, &name)?.ok_or("file not found")?;
                info(m.dir, if m.dir { 0 } else { m.size }, m.modified_ms)
            }
            CreateDirectory => {
                let _ = open(
                    Some(&parent),
                    &name,
                    DIRECTORY,
                    FILE_CREATE,
                    FILE_DIRECTORY_FILE,
                    PINNED,
                )?;
                ok()
            }
            ReadDirectory => read_directory(directory(&parent, &name)?),
            ReadText | WriteText => Err("invalid provider operation".into()),
        }
    }
}
