//! Instance-local filesystem routing. Providers receive paths relative to their mount.
use crate::{fs_contract::FsOp, limits, Result, Type, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use FsOp::*;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[path = "filesystem_unix.rs"]
mod restricted_native;
#[cfg(windows)]
#[path = "filesystem_windows.rs"]
mod restricted_native;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum FsMode {
    Disabled,
    Restricted,
    Full,
}
impl FsMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "disabled" => Ok(Self::Disabled),
            "restricted" => Ok(Self::Restricted),
            "full" => Ok(Self::Full),
            _ => Err("invalid filesystem mode".into()),
        }
    }
}
/// A trusted provider implements the eighteen binary filesystem operations.
/// ReadText and WriteText are UTF-8 adapters, not additional storage operations.
pub trait FileSystemProvider: Send + Sync {
    fn supports(&self, _op: FsOp) -> bool {
        true
    }
    fn call(&mut self, op: FsOp, args: &[Value]) -> Result<Value>;
    /// The real path of the program file at `path` (relative to the mount), which
    /// `std/process` may start. Only native shares have one.
    fn program(&self, _path: &str) -> Result<std::path::PathBuf> {
        Err("only programs in a shared native folder can be started".into())
    }
}
const ALL: u32 = (1 << 18) - 1;
/// One byte more than the memory budget allows, so that a larger file is refused before
/// all of it has been read.
#[cfg(not(target_arch = "wasm32"))]
fn readable() -> usize {
    (limits::allowance() / 64).saturating_add(1)
}
fn text(v: &Value) -> Result<&str> {
    if let Value::String(s) = v {
        Ok(s)
    } else {
        Err("expected filesystem path or text".into())
    }
}
fn integer(v: &Value) -> Result<u64> {
    if let Value::Int(n) = v {
        u64::try_from(*n).map_err(|_| "negative filesystem offset or length".into())
    } else {
        Err("expected filesystem integer".into())
    }
}
fn count(n: u64) -> Result<usize> {
    usize::try_from(n).map_err(|_| "filesystem size out of range".into())
}
fn size(n: u64) -> Result<Value> {
    Ok(Value::Int(
        i64::try_from(n).map_err(|_| "filesystem size out of range")?,
    ))
}
fn bytes(v: &Value) -> Result<Vec<u8>> {
    if let Value::Sequence(_, vs) = v {
        vs.iter()
            .map(|v| {
                if let Value::Byte(b) = v {
                    Ok(*b)
                } else {
                    Err("expected byte".into())
                }
            })
            .collect()
    } else {
        Err("expected byte slice".into())
    }
}
fn byte_value(b: &[u8]) -> Result<Value> {
    limits::admit(b.len(), 64)?;
    let mut items = limits::room(b.len())?;
    items.extend(b.iter().copied().map(Value::Byte));
    Value::make(Type::Slice(Arc::new(Type::Byte)), items)
}
fn listing(names: impl IntoIterator<Item = String>) -> Result<Value> {
    let names: Vec<_> = names
        .into_iter()
        .map(|s| Value::text(&s))
        .collect::<Result<_>>()?;
    Value::make(Type::Slice(Arc::new(Type::String)), names)
}
fn info(dir: bool, len: u64, modified: i64) -> Result<Value> {
    Value::make(
        FsOp::FileInfo.signature().result.unwrap(),
        vec![Value::Bool(dir), size(len)?, Value::Int(modified)],
    )
}
fn ok() -> Result<Value> {
    Ok(Value::Bool(true))
}
/// Restricted paths deliberately reject parent traversal instead of resolving it.
fn normalize(path: &str) -> Result<String> {
    if path.contains(['\0', '\\', ':', '\r', '\n']) {
        return Err("invalid virtual filesystem path".into());
    }
    let mut parts = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => return Err("filesystem parent traversal denied".into()),
            _ => parts.push(p),
        }
    }
    Ok(format!("/{}", parts.join("/")))
}
fn relative<'a>(root: &str, path: &'a str) -> Option<&'a str> {
    if root == path {
        Some("")
    } else if root == "/" {
        path.strip_prefix('/')
    } else {
        path.strip_prefix(root)?.strip_prefix('/')
    }
}
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}
fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

struct Mount {
    writable: bool,
    file: bool,
    resources: bool,
    provider: Backend,
}
enum Backend {
    Local(Box<dyn FileSystemProvider>),
    External { token: u64, mask: u32 },
}
pub(crate) enum Dispatch {
    Value(Value),
    External(u64, Vec<Value>),
}
pub(crate) struct Vfs {
    mode: FsMode,
    ceiling: FsMode,
    mounts: BTreeMap<String, Mount>,
    pending_listing: Option<(u64, BTreeSet<String>)>,
    #[cfg(not(target_arch = "wasm32"))]
    native: Option<NativeProvider>,
}
impl Vfs {
    pub(crate) fn new() -> Self {
        Self {
            mode: FsMode::Restricted,
            ceiling: FsMode::Full,
            mounts: BTreeMap::new(),
            pending_listing: None,
            #[cfg(not(target_arch = "wasm32"))]
            native: None,
        }
    }
    pub(crate) fn mode(&self) -> FsMode {
        self.mode
    }
    pub(crate) fn restrict(&mut self, mode: FsMode) {
        self.ceiling = self.ceiling.min(mode);
        self.mode = self.mode.min(mode);
    }
    pub(crate) fn set_mode(&mut self, mode: FsMode) -> Result<()> {
        if mode > self.mode || mode > self.ceiling {
            return Err("filesystem mode cannot be widened".into());
        }
        self.restrict(mode);
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn standalone(&mut self) {
        self.native = Some(NativeProvider::full());
        self.mode = self.ceiling;
    }
    fn mount(&mut self, path: &str, mount: Mount) -> Result<()> {
        if self.mode == FsMode::Disabled {
            return Err("filesystem disabled".into());
        }
        let path = normalize(path)?;
        if path == "/" && mount.file {
            return Err("root cannot be a file".into());
        }
        if self.mounts.contains_key(&path)
            || self.mounts.iter().any(|(p, m)| {
                (m.file && relative(p, &path).is_some())
                    || (mount.file && relative(&path, p).is_some())
            })
        {
            return Err("conflicting filesystem mount".into());
        }
        self.mounts.insert(path, mount);
        Ok(())
    }
    pub(crate) fn share(
        &mut self,
        path: &str,
        writable: bool,
        file: bool,
        provider: Box<dyn FileSystemProvider>,
    ) -> Result<()> {
        self.mount(
            path,
            Mount {
                writable,
                file,
                resources: false,
                provider: Backend::Local(provider),
            },
        )
    }
    pub(crate) fn share_external(
        &mut self,
        path: &str,
        writable: bool,
        file: bool,
        token: u64,
        mask: u32,
    ) -> Result<()> {
        if token == 0
            || mask & !ALL != 0
            || self
                .mounts
                .values()
                .any(|m| matches!(&m.provider, Backend::External { token: t, .. } if *t == token))
        {
            return Err("invalid filesystem provider registration".into());
        }
        self.mount(
            path,
            Mount {
                writable,
                file,
                resources: false,
                provider: Backend::External { token, mask },
            },
        )
    }
    pub(crate) fn share_resources(
        &mut self,
        path: &str,
        resources: BTreeMap<String, Vec<u8>>,
    ) -> Result<()> {
        let provider = MemoryProvider {
            files: resources,
            dirs: BTreeSet::from([String::new()]),
            single: false,
        };
        self.mount(
            path,
            Mount {
                writable: false,
                file: false,
                resources: true,
                provider: Backend::Local(Box::new(provider)),
            },
        )
    }
    pub(crate) fn revoke_resources(&mut self) {
        self.mounts.retain(|_, m| !m.resources);
    }
    pub(crate) fn unshare(&mut self, path: &str, file: bool) -> Result<()> {
        let path = normalize(path)?;
        if self.mounts.get(&path).is_none_or(|m| m.file != file) {
            return Err("unknown filesystem mount".into());
        }
        self.mounts.remove(&path);
        Ok(())
    }
    // The browser build has no native filesystem, so `restricted` changes nothing there.
    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
    pub(crate) fn supports(&self, op: FsOp, restricted: bool) -> bool {
        if self.mode == FsMode::Disabled {
            return false;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !restricted && self.mode == FsMode::Full && self.native.is_some() {
            return true;
        }
        self.mounts.values().any(|m| {
            (!op.writes() || m.writable)
                && match &m.provider {
                    Backend::Local(p) => p.supports(op.provider_op()),
                    Backend::External { mask, .. } => mask & op.bit() != 0,
                }
        })
    }
    pub(crate) fn has_external(&self, token: u64) -> bool {
        self.mounts
            .values()
            .any(|m| matches!(&m.provider, Backend::External {token:t,..} if *t==token))
    }
    fn locate(&self, path: &str) -> Option<String> {
        self.mounts
            .iter()
            .filter(|(p, _)| relative(p, path).is_some())
            .max_by_key(|(p, _)| p.len())
            .map(|(p, _)| p.clone())
    }
    pub(crate) fn dispatch(
        &mut self,
        op: FsOp,
        args: Vec<Value>,
        restricted: bool,
    ) -> Result<Dispatch> {
        if self.mode == FsMode::Disabled {
            return Err("filesystem disabled".into());
        }
        crate::contracts::check_args(&op.signature().args, &args)?;
        for v in &args {
            if matches!(v, Value::Int(_)) {
                integer(v)?;
            }
        }
        if op == ReadFileRange {
            count(integer(&args[2])?)?;
        }
        let raw = text(&args[0])?;
        let full = self.mode == FsMode::Full && !restricted;
        let virtual_path = normalize(raw);
        let root = virtual_path.as_ref().ok().and_then(|p| self.locate(p));
        if root.is_none() && full {
            if op.two_paths()
                && normalize(text(&args[1])?)
                    .ok()
                    .and_then(|p| self.locate(&p))
                    .is_some()
            {
                return Err("cross-provider filesystem operation denied".into());
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(native) = &mut self.native {
                return Ok(Dispatch::Value(run_provider(native, op, args)?));
            }
        }
        let path = virtual_path?;
        let Some(root) = root else {
            if path == "/" || self.mounts.keys().any(|p| relative(&path, p).is_some()) {
                return Ok(Dispatch::Value(match op {
                    Exists | IsDirectory => Value::Bool(true),
                    IsFile => Value::Bool(false),
                    FileInfo => info(true, 0, -1)?,
                    ReadDirectory => listing(
                        self.mounts
                            .keys()
                            .filter_map(|p| relative(&path, p))
                            .filter(|p| !p.is_empty())
                            .map(|p| p.split('/').next().unwrap().to_owned())
                            .collect::<BTreeSet<_>>(),
                    )?,
                    _ => return Err("virtual directory is not writable".into()),
                }));
            }
            return Err("filesystem path not shared".into());
        };
        let children: BTreeSet<String> = self
            .mounts
            .keys()
            .filter_map(|p| relative(&path, p))
            .filter(|p| !p.is_empty())
            .map(|p| p.split('/').next().unwrap().to_owned())
            .collect();
        if self.mounts[&root].file && root != path {
            return Err("filesystem path is below a single-file mount".into());
        }
        if !children.is_empty() {
            match op {
                Exists | IsDirectory => return Ok(Dispatch::Value(Value::Bool(true))),
                IsFile => return Ok(Dispatch::Value(Value::Bool(false))),
                FileInfo => return Ok(Dispatch::Value(info(true, 0, -1)?)),
                ReadDirectory => {}
                _ => return Err("operation on virtual mount ancestor denied".into()),
            }
        }
        let mut args = args;
        args[0] = Value::text(relative(&root, &path).unwrap())?;
        if op.two_paths() {
            let dest = normalize(text(&args[1])?)?;
            if self.locate(&dest).as_deref() != Some(&root) {
                return Err("cross-provider filesystem operation denied".into());
            }
            if dest == path
                || (self.mounts[&root].file && dest != root)
                || (!self.mounts[&root].file && dest == root)
                || self
                    .mounts
                    .keys()
                    .any(|p| relative(&dest, p).is_some_and(|r| !r.is_empty()))
            {
                return Err("invalid filesystem destination".into());
            }
            args[1] = Value::text(relative(&root, &dest).unwrap())?;
        }
        let mount = self.mounts.get_mut(&root).unwrap();
        if op.writes() && !mount.writable {
            return Err("filesystem mount is read-only".into());
        }
        if !mount.file
            && text(&args[0])?.is_empty()
            && matches!(op, RemoveDirectory | Rename | RemoveFile)
        {
            return Err("cannot remove or rename mount root".into());
        }
        match &mut mount.provider {
            Backend::Local(p) => {
                let result = run_provider(p.as_mut(), op, args);
                if op == ReadDirectory && !children.is_empty() {
                    return Ok(Dispatch::Value(match result {
                        Ok(value) => merge_listing(value, &children)?,
                        Err(_) => listing(children)?,
                    }));
                }
                Ok(Dispatch::Value(result?))
            }
            Backend::External { token, mask } => {
                if *mask & op.bit() == 0 {
                    return Err("filesystem operation unavailable".into());
                }
                // The trusted SDK receives the mount token and relative paths, not a guest-selected provider.
                self.pending_listing = if op == ReadDirectory && !children.is_empty() {
                    Some((*token, children))
                } else {
                    None
                };
                args[0] = Value::text(&format!("{token}/{}", text(&args[0])?))?;
                Ok(Dispatch::External(*token, args))
            }
        }
    }
    /// The real path of a program file that lies in a shared native folder or is a
    /// shared native file. Native access in full mode alone is not enough.
    pub(crate) fn program(&self, path: &str) -> Result<std::path::PathBuf> {
        if self.mode == FsMode::Disabled {
            return Err("filesystem disabled".into());
        }
        let path = normalize(path)?;
        let root = self
            .locate(&path)
            .ok_or("the program is not in a shared folder")?;
        match &self.mounts[&root].provider {
            Backend::Local(provider) => provider.program(relative(&root, &path).unwrap_or("")),
            Backend::External { .. } => {
                Err("only programs in a shared native folder can be started".into())
            }
        }
    }
    pub(crate) fn merge_response(&self, token: u64, value: Value) -> Result<Value> {
        if let Some((t, names)) = &self.pending_listing {
            if *t == token {
                return merge_listing(value, names);
            }
        }
        Ok(value)
    }
}
fn merge_listing(value: Value, children: &BTreeSet<String>) -> Result<Value> {
    let Value::Sequence(_, items) = value else {
        return Err("filesystem listing type mismatch".into());
    };
    let mut names = children.clone();
    for item in items.iter() {
        names.insert(text(item)?.to_owned());
    }
    listing(names)
}
fn run_provider(p: &mut dyn FileSystemProvider, op: FsOp, mut args: Vec<Value>) -> Result<Value> {
    if !p.supports(op.provider_op()) {
        return Err("filesystem operation unavailable".into());
    }
    if op == WriteText {
        args[1] = byte_value(text(&args[1])?.as_bytes())?;
    }
    let v = p.call(op.provider_op(), &args)?;
    v.validate()?;
    if Some(v.ty()) != op.provider_op().signature().result {
        return Err("filesystem provider result type mismatch".into());
    }
    if op == ReadText {
        let b = bytes(&v)?;
        return Value::text(std::str::from_utf8(&b).map_err(|_| "file is not UTF-8")?);
    }
    Ok(v)
}

/// In-memory provider, also used to expose individual files or read-only resources.
#[derive(Default)]
pub struct MemoryProvider {
    files: BTreeMap<String, Vec<u8>>,
    dirs: BTreeSet<String>,
    single: bool,
}
impl MemoryProvider {
    pub fn new() -> Self {
        Self {
            dirs: BTreeSet::from([String::new()]),
            ..Self::default()
        }
    }
    pub fn file(data: Vec<u8>) -> Self {
        Self {
            files: BTreeMap::from([(String::new(), data)]),
            dirs: BTreeSet::new(),
            single: true,
        }
    }
    fn ensure_parent(&self, p: &str) -> Result<()> {
        if self.single && p.is_empty() || self.dirs.contains(parent(p)) && !self.dirs.contains(p) {
            Ok(())
        } else {
            Err("invalid file destination".into())
        }
    }
    fn get(&self, p: &str) -> Result<&Vec<u8>> {
        self.files.get(p).ok_or_else(|| "file not found".into())
    }
    fn get_mut(&mut self, p: &str) -> Result<&mut Vec<u8>> {
        self.files.get_mut(p).ok_or_else(|| "file not found".into())
    }
}
impl FileSystemProvider for MemoryProvider {
    fn call(&mut self, op: FsOp, a: &[Value]) -> Result<Value> {
        let p = text(&a[0])?;
        match op {
            ReadFile => byte_value(self.get(p)?),
            ReadFileRange => {
                let b = self.get(p)?;
                let start = usize::try_from(integer(&a[1])?)
                    .unwrap_or(usize::MAX)
                    .min(b.len());
                let end = start.saturating_add(count(integer(&a[2])?)?).min(b.len());
                byte_value(&b[start..end])
            }
            WriteFile => {
                self.ensure_parent(p)?;
                self.files.insert(p.into(), bytes(&a[1])?);
                ok()
            }
            WriteFileRange => {
                self.ensure_parent(p)?;
                let b = bytes(&a[1])?;
                let off = usize::try_from(integer(&a[2])?).map_err(|_| "memory file offset")?;
                let end = off.checked_add(b.len()).ok_or("memory file size")?;
                if end > crate::limits::MEMORY_FILE_BYTES_GUARD {
                    return Err("memory file size limit".into());
                }
                let f = self.files.entry(p.into()).or_default();
                if f.len() < end {
                    f.resize(end, 0);
                }
                f[off..end].copy_from_slice(&b);
                ok()
            }
            AppendFile => {
                self.ensure_parent(p)?;
                let b = bytes(&a[1])?;
                let f = self.files.entry(p.into()).or_default();
                if f.len().saturating_add(b.len()) > crate::limits::MEMORY_FILE_BYTES_GUARD {
                    return Err("memory file size limit".into());
                }
                f.extend(b);
                ok()
            }
            TruncateFile => {
                let n = usize::try_from(integer(&a[1])?).map_err(|_| "memory file size")?;
                if n > crate::limits::MEMORY_FILE_BYTES_GUARD {
                    return Err("memory file size limit".into());
                }
                self.get_mut(p)?.resize(n, 0);
                ok()
            }
            CreateFile => {
                self.ensure_parent(p)?;
                if self.files.contains_key(p) {
                    return Err("file already exists".into());
                }
                self.files.insert(p.into(), vec![]);
                ok()
            }
            RemoveFile => {
                self.files.remove(p).ok_or("file not found")?;
                ok()
            }
            CopyFile => {
                let d = text(&a[1])?;
                self.ensure_parent(d)?;
                let b = self.get(p)?.clone();
                self.files.insert(d.into(), b);
                ok()
            }
            Rename => {
                let d = text(&a[1])?;
                if self.dirs.contains(d) || self.files.contains_key(d) {
                    return Err("destination exists".into());
                }
                self.ensure_parent(d)?;
                if let Some(b) = self.files.remove(p) {
                    self.files.insert(d.into(), b);
                    return ok();
                }
                if !self.dirs.contains(p) || p.is_empty() || d.starts_with(&format!("{p}/")) {
                    return Err("invalid directory rename".into());
                }
                let prefix = format!("{p}/");
                let fs: Vec<_> = self
                    .files
                    .keys()
                    .filter(|k| k.starts_with(&prefix))
                    .cloned()
                    .collect();
                let ds: Vec<_> = self
                    .dirs
                    .iter()
                    .filter(|k| k.as_str() == p || k.starts_with(&prefix))
                    .cloned()
                    .collect();
                for k in fs {
                    let b = self.files.remove(&k).unwrap();
                    self.files.insert(format!("{d}{}", &k[p.len()..]), b);
                }
                for k in ds {
                    self.dirs.remove(&k);
                    self.dirs.insert(format!("{d}{}", &k[p.len()..]));
                }
                ok()
            }
            Exists => Ok(Value::Bool(
                self.files.contains_key(p) || self.dirs.contains(p),
            )),
            IsFile => Ok(Value::Bool(self.files.contains_key(p))),
            IsDirectory => Ok(Value::Bool(self.dirs.contains(p))),
            FileSize => size(self.get(p)?.len() as u64),
            FileInfo => {
                if self.dirs.contains(p) {
                    info(true, 0, -1)
                } else {
                    info(false, self.get(p)?.len() as u64, -1)
                }
            }
            CreateDirectory => {
                if self.single
                    || !self.dirs.contains(parent(p))
                    || self.files.contains_key(p)
                    || !self.dirs.insert(p.into())
                {
                    return Err("invalid directory creation".into());
                }
                ok()
            }
            ReadDirectory => {
                if !self.dirs.contains(p) {
                    return Err("directory not found".into());
                }
                listing(
                    self.files
                        .keys()
                        .chain(self.dirs.iter())
                        .filter(|k| !k.is_empty() && k.as_str() != p && parent(k) == p)
                        .map(|k| basename(k).to_owned())
                        .collect::<BTreeSet<_>>(),
                )
            }
            RemoveDirectory => {
                if p.is_empty()
                    || !self.dirs.contains(p)
                    || self
                        .files
                        .keys()
                        .chain(self.dirs.iter())
                        .any(|k| k.as_str() != p && parent(k) == p)
                {
                    return Err("directory not empty or missing".into());
                }
                self.dirs.remove(p);
                ok()
            }
            ReadText | WriteText => Err("invalid provider operation".into()),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub struct NativeProvider {
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        windows
    ))]
    restricted: Option<restricted_native::RestrictedNative>,
    /// The shared folder or file, as the host gave it, with links resolved.
    shared: Option<std::path::PathBuf>,
}
#[cfg(not(target_arch = "wasm32"))]
impl NativeProvider {
    fn full() -> Self {
        Self {
            #[cfg(any(
                target_os = "linux",
                target_os = "macos",
                target_os = "freebsd",
                windows
            ))]
            restricted: None,
            shared: None,
        }
    }
    pub fn shared(path: &std::path::Path, file: bool) -> Result<Self> {
        #[cfg(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "freebsd",
            windows
        ))]
        {
            Ok(Self {
                restricted: Some(restricted_native::RestrictedNative::new(path, file)?),
                shared: Some(std::fs::canonicalize(path).map_err(|e| e.to_string())?),
            })
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "freebsd",
            windows
        )))]
        {
            let _ = (path, file);
            Err("restricted native shares require a secure native provider on this platform".into())
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
impl FileSystemProvider for NativeProvider {
    fn program(&self, path: &str) -> Result<std::path::PathBuf> {
        let root = self
            .shared
            .as_ref()
            .ok_or("only programs in a shared native folder can be started")?;
        let real = if path.is_empty() {
            root.clone()
        } else {
            root.join(path)
        }
        .canonicalize()
        .map_err(|e| format!("program: {e}"))?;
        // A link inside the share must not lead to a program outside of it.
        if !real.starts_with(root) {
            return Err("the program lies outside the shared folder".into());
        }
        if !real.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("the program is not a file".into());
        }
        Ok(real)
    }
    fn call(&mut self, op: FsOp, a: &[Value]) -> Result<Value> {
        use std::{
            fs,
            io::{Read, Seek, SeekFrom, Write},
            time::UNIX_EPOCH,
        };
        #[cfg(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "freebsd",
            windows
        ))]
        if let Some(provider) = &self.restricted {
            return provider.call(op, a);
        }
        let p = std::path::PathBuf::from(text(&a[0])?);
        let ioerr = |e: std::io::Error| e.to_string();
        match op {
            ReadFile | ReadFileRange => {
                let mut f = fs::File::open(p).map_err(ioerr)?;
                if !f.metadata().map_err(ioerr)?.is_file() {
                    return Err("not a regular file".into());
                }
                let n = if op == ReadFileRange {
                    f.seek(SeekFrom::Start(integer(&a[1])?)).map_err(ioerr)?;
                    count(integer(&a[2])?)?.min(readable())
                } else {
                    readable()
                };
                let mut b = vec![];
                f.take(n as u64).read_to_end(&mut b).map_err(ioerr)?;
                byte_value(&b)
            }
            WriteFile => {
                fs::write(p, bytes(&a[1])?).map_err(ioerr)?;
                ok()
            }
            WriteFileRange => {
                let mut f = fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(false)
                    .open(p)
                    .map_err(ioerr)?;
                f.seek(SeekFrom::Start(integer(&a[2])?)).map_err(ioerr)?;
                f.write_all(&bytes(&a[1])?).map_err(ioerr)?;
                ok()
            }
            AppendFile => {
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(p)
                    .map_err(ioerr)?
                    .write_all(&bytes(&a[1])?)
                    .map_err(ioerr)?;
                ok()
            }
            TruncateFile => {
                fs::OpenOptions::new()
                    .write(true)
                    .open(p)
                    .map_err(ioerr)?
                    .set_len(integer(&a[1])?)
                    .map_err(ioerr)?;
                ok()
            }
            CreateFile => {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(p)
                    .map_err(ioerr)?;
                ok()
            }
            RemoveFile => {
                fs::remove_file(p).map_err(ioerr)?;
                ok()
            }
            CopyFile => {
                fs::copy(p, std::path::PathBuf::from(text(&a[1])?)).map_err(ioerr)?;
                ok()
            }
            Rename => {
                fs::rename(p, std::path::PathBuf::from(text(&a[1])?)).map_err(ioerr)?;
                ok()
            }
            Exists | IsFile | IsDirectory => match fs::metadata(p) {
                Ok(m) => Ok(Value::Bool(match op {
                    Exists => true,
                    IsFile => m.is_file(),
                    _ => m.is_dir(),
                })),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Bool(false)),
                Err(e) => Err(e.to_string()),
            },
            FileSize => {
                let m = fs::metadata(p).map_err(ioerr)?;
                if !m.is_file() {
                    return Err("not a regular file".into());
                }
                size(m.len())
            }
            FileInfo => {
                let m = fs::metadata(p).map_err(ioerr)?;
                let modified = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .and_then(|t| i64::try_from(t.as_millis()).ok())
                    .unwrap_or(-1);
                info(m.is_dir(), if m.is_dir() { 0 } else { m.len() }, modified)
            }
            CreateDirectory => {
                fs::create_dir(p).map_err(ioerr)?;
                ok()
            }
            ReadDirectory => {
                let mut names = BTreeSet::new();
                for entry in fs::read_dir(p).map_err(ioerr)? {
                    let entry = entry.map_err(ioerr)?;
                    names.insert(
                        entry
                            .file_name()
                            .into_string()
                            .map_err(|_| "non-UTF8 filename")?,
                    );
                }
                listing(names)
            }
            RemoveDirectory => {
                fs::remove_dir(p).map_err(ioerr)?;
                ok()
            }
            ReadText | WriteText => Err("invalid provider operation".into()),
        }
    }
}
