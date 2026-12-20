//! Descriptor-relative operations for restricted native shares. No guest path
//! is resolved relative to the process working directory or a mutable pathname.
#![allow(unsafe_code)]
use super::*;
use std::{
    ffi::{CStr, CString},
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    os::{
        fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Component, Path},
};

pub(super) struct RestrictedNative {
    root: OwnedFd,
    file: Option<CString>,
}
fn error() -> String {
    std::io::Error::last_os_error().to_string()
}
fn c(s: &[u8]) -> Result<CString> {
    CString::new(s).map_err(|_| "invalid native path".into())
}
fn fd(n: RawFd) -> Result<OwnedFd> {
    if n < 0 {
        Err(error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(n) })
    }
}
fn open_at(parent: RawFd, name: &CStr, flags: i32) -> Result<OwnedFd> {
    fd(unsafe {
        libc::openat(
            parent,
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            0o666 as libc::c_uint,
        )
    })
}
fn dup(dir: &OwnedFd) -> Result<OwnedFd> {
    fd(unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) })
}
fn directory(parent: RawFd, name: &CStr) -> Result<OwnedFd> {
    open_at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY)
}
fn stat(parent: &OwnedFd, name: &CStr) -> Result<Option<libc::stat>> {
    let mut m = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            m.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        let e = std::io::Error::last_os_error();
        return if e.kind() == std::io::ErrorKind::NotFound {
            Ok(None)
        } else {
            Err(e.to_string())
        };
    }
    let m = unsafe { m.assume_init() };
    let kind = m.st_mode & libc::S_IFMT;
    if kind != libc::S_IFDIR && kind != libc::S_IFREG {
        return Err("restricted filesystem refuses symlinks and special files".into());
    }
    if kind == libc::S_IFREG && m.st_nlink != 1 {
        return Err("restricted filesystem refuses multiply linked files".into());
    }
    Ok(Some(m))
}
fn regular(parent: &OwnedFd, name: &CStr, flags: i32, create: bool) -> Result<File> {
    let flags = match stat(parent, name)? {
        Some(m) if m.st_mode & libc::S_IFMT == libc::S_IFREG => flags,
        Some(_) => return Err("not a regular file".into()),
        None if create => flags | libc::O_CREAT | libc::O_EXCL,
        None => return Err("file not found".into()),
    };
    let f = File::from(open_at(parent.as_raw_fd(), name, flags)?);
    let m = f.metadata().map_err(|e| e.to_string())?;
    if !m.is_file() || m.nlink() != 1 {
        return Err("restricted filesystem refuses nonregular or multiply linked files".into());
    }
    Ok(f)
}
fn syscall(n: i32) -> Result<()> {
    if n == 0 {
        Ok(())
    } else {
        Err(error())
    }
}
impl RestrictedNative {
    pub(super) fn new(path: &Path, file: bool) -> Result<Self> {
        // The host chooses the actual grant; resolve any host-selected alias
        // once, then pin the directory chain without following mutable links.
        let path = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
        let name = if file {
            Some(c(path.file_name().ok_or("invalid file share")?.as_bytes())?)
        } else {
            None
        };
        let base = if file {
            path.parent().ok_or("invalid file share parent")?
        } else {
            &path
        };
        let mut root = directory(libc::AT_FDCWD, &c(b"/")?)?;
        for part in base.components() {
            match part {
                Component::RootDir => {}
                Component::Normal(p) => {
                    root = directory(root.as_raw_fd(), &c(p.as_bytes())?)?;
                }
                _ => return Err("invalid native grant path".into()),
            }
        }
        if let Some(name) = &name {
            if stat(&root, name)?.is_none_or(|m| m.st_mode & libc::S_IFMT != libc::S_IFREG) {
                return Err("not a regular file share".into());
            }
        }
        Ok(Self { root, file: name })
    }
    fn resolve(&self, path: &str) -> Result<(OwnedFd, CString)> {
        if let Some(name) = &self.file {
            if !path.is_empty() {
                return Err("invalid single-file path".into());
            }
            return Ok((dup(&self.root)?, name.clone()));
        }
        let mut parent = dup(&self.root)?;
        if path.is_empty() {
            return Ok((parent, c(b".")?));
        }
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':', '\0']) {
                return Err("invalid provider path".into());
            }
            let name = c(part.as_bytes())?;
            if parts.peek().is_none() {
                return Ok((parent, name));
            }
            parent = directory(parent.as_raw_fd(), &name)?;
        }
        Err("invalid provider path".into())
    }
    pub(super) fn call(&self, op: FsOp, a: &[Value]) -> Result<Value> {
        let path = text(&a[0])?;
        let (parent, name) = self.resolve(path)?;
        let d = parent.as_raw_fd();
        let n = name.as_ptr();
        let ioerr = |e: std::io::Error| e.to_string();
        match op {
            ReadFile | ReadFileRange => {
                let mut f = regular(&parent, &name, libc::O_RDONLY, false)?;
                let limit = if op == ReadFileRange {
                    f.seek(SeekFrom::Start(integer(&a[1])?)).map_err(ioerr)?;
                    count(integer(&a[2])?)?
                } else {
                    LIMIT + 1
                };
                let mut b = vec![];
                f.take(limit as u64).read_to_end(&mut b).map_err(ioerr)?;
                byte_value(&b)
            }
            WriteFile => {
                let mut f = regular(&parent, &name, libc::O_WRONLY, true)?;
                f.set_len(0).map_err(ioerr)?;
                f.write_all(&bytes(&a[1])?).map_err(ioerr)?;
                ok()
            }
            WriteFileRange => {
                let mut f = regular(&parent, &name, libc::O_WRONLY, true)?;
                f.seek(SeekFrom::Start(integer(&a[2])?)).map_err(ioerr)?;
                f.write_all(&bytes(&a[1])?).map_err(ioerr)?;
                ok()
            }
            AppendFile => {
                regular(&parent, &name, libc::O_WRONLY | libc::O_APPEND, true)?
                    .write_all(&bytes(&a[1])?)
                    .map_err(ioerr)?;
                ok()
            }
            TruncateFile => {
                regular(&parent, &name, libc::O_WRONLY, false)?
                    .set_len(integer(&a[1])?)
                    .map_err(ioerr)?;
                ok()
            }
            CreateFile => {
                if stat(&parent, &name)?.is_some() {
                    return Err("file already exists".into());
                }
                let _ = open_at(d, &name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
                ok()
            }
            RemoveFile => {
                if stat(&parent, &name)?.is_none_or(|m| m.st_mode & libc::S_IFMT != libc::S_IFREG) {
                    return Err("not a regular file".into());
                }
                syscall(unsafe { libc::unlinkat(d, n, 0) })?;
                ok()
            }
            CopyFile => {
                let dst = text(&a[1])?;
                if dst == path {
                    return Err("identical filesystem source and destination".into());
                }
                let (dp, dn) = self.resolve(dst)?;
                let mut src = regular(&parent, &name, libc::O_RDONLY, false)?;
                let mut dest = regular(&dp, &dn, libc::O_WRONLY, true)?;
                let sm = src.metadata().map_err(ioerr)?;
                let dm = dest.metadata().map_err(ioerr)?;
                if sm.dev() == dm.dev() && sm.ino() == dm.ino() {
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
                syscall(unsafe { libc::renameat(d, n, dp.as_raw_fd(), dn.as_ptr()) })?;
                ok()
            }
            Exists | IsFile | IsDirectory => {
                let m = stat(&parent, &name)?;
                Ok(Value::Bool(m.is_some_and(|m| match op {
                    Exists => true,
                    IsFile => m.st_mode & libc::S_IFMT == libc::S_IFREG,
                    _ => m.st_mode & libc::S_IFMT == libc::S_IFDIR,
                })))
            }
            FileSize => {
                let m = stat(&parent, &name)?.ok_or("file not found")?;
                if m.st_mode & libc::S_IFMT != libc::S_IFREG {
                    return Err("not a regular file".into());
                }
                size(m.st_size.try_into().map_err(|_| "invalid file size")?)
            }
            FileInfo => {
                let m = stat(&parent, &name)?.ok_or("file not found")?;
                let dir = m.st_mode & libc::S_IFMT == libc::S_IFDIR;
                info(
                    dir,
                    if dir {
                        0
                    } else {
                        m.st_size.try_into().map_err(|_| "invalid file size")?
                    },
                    (m.st_mtime as i64).saturating_mul(1000),
                )
            }
            CreateDirectory => {
                syscall(unsafe { libc::mkdirat(d, n, 0o777 as libc::mode_t) })?;
                ok()
            }
            RemoveDirectory => {
                if stat(&parent, &name)?.is_none_or(|m| m.st_mode & libc::S_IFMT != libc::S_IFDIR) {
                    return Err("not a directory".into());
                }
                syscall(unsafe { libc::unlinkat(d, n, libc::AT_REMOVEDIR) })?;
                ok()
            }
            ReadDirectory => {
                let opened = directory(d, &name)?;
                read_directory(opened)
            }
            ReadText | WriteText => Err("invalid provider operation".into()),
        }
    }
}
fn read_directory(dir: OwnedFd) -> Result<Value> {
    struct Stream(*mut libc::DIR);
    impl Drop for Stream {
        fn drop(&mut self) {
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
    let raw = dir.into_raw_fd();
    let stream = unsafe { libc::fdopendir(raw) };
    if stream.is_null() {
        let e = error();
        unsafe {
            libc::close(raw);
        };
        return Err(e);
    }
    let stream = Stream(stream);
    let mut names = BTreeSet::new();
    loop {
        #[cfg(target_os = "linux")]
        let errno = unsafe { libc::__errno_location() };
        #[cfg(target_os = "macos")]
        let errno = unsafe { libc::__error() };
        unsafe {
            *errno = 0;
        }
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            if unsafe { *errno } != 0 {
                return Err(error());
            }
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }
            .to_str()
            .map_err(|_| "non-UTF8 filename")?;
        if name == "." || name == ".." {
            continue;
        }
        names.insert(name.to_owned());
        if names.len() > LIMIT {
            return Err("directory listing limit".into());
        }
    }
    listing(names)
}
