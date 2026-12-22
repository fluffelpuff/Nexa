//! Loading `.nxdynlb` libraries while a program runs (`LoadLib`, `ResolveFromLib`).
//!
//! The files are read through the VM file system with the rights of the calling code,
//! one after the other: first the library asked for, then each library it needs that the
//! program does not have yet, from the folder of the first file. Linking reuses the
//! linker; a library becomes visible only once all of it has been checked.

/// The two operations behind `LoadLib` and `ResolveFromLib`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DynLibOp {
    /// `(string path) -> (string, error)`: the library's identity.
    Load,
    /// `(string library, string name, int major, int minor, int slot) -> error`: puts the
    /// export into the calling module's state slot, which holds `?callable(...)`.
    Resolve,
}

/// Most library files one `LoadLib` reads.
#[cfg(feature = "runtime")]
const MAX_FILES: usize = 256;

/// What a load needs next.
#[cfg(feature = "runtime")]
pub(crate) enum Step {
    /// The file at this VM path.
    Read(String),
    /// Everything is read: identity and bytes, the library asked for first.
    Link(Vec<(String, Vec<u8>)>),
}

/// A load in progress. It lives in the task while a file is read.
#[cfg(feature = "runtime")]
#[derive(Clone, Debug)]
pub(crate) struct Loading {
    path: String,
    folder: String,
    files: Vec<(String, Vec<u8>)>,
    /// The identity of the library being read; `None` while the first file is read.
    reading: Option<String>,
}

#[cfg(feature = "runtime")]
impl Loading {
    pub(crate) fn new(path: &str) -> crate::Result<Self> {
        if path.is_empty() {
            return Err("LoadLib needs a path".into());
        }
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        Ok(Self {
            path: path.to_owned(),
            folder: folder.to_owned(),
            files: Vec::new(),
            reading: None,
        })
    }

    /// The path of the file being read, for error messages.
    pub(crate) fn current(&self) -> String {
        match &self.reading {
            None => self.path.clone(),
            Some(identity) => self.file_of(identity),
        }
    }

    fn file_of(&self, identity: &str) -> String {
        if self.folder.is_empty() {
            format!("{identity}.nxdynlb")
        } else {
            format!("{}/{identity}.nxdynlb", self.folder)
        }
    }

    /// Takes the content of the file that was read.
    pub(crate) fn add(&mut self, bytes: Vec<u8>) -> crate::Result<()> {
        let (_, library, metadata) = crate::binary::read_linking_metadata(&bytes)
            .map_err(|e| format!("{}: {e}", self.current()))?;
        let identity = match (&self.reading, metadata.identity) {
            (None, Some(identity)) if library => identity,
            (None, _) => return Err(format!("{} is no Nexa library", self.path)),
            (Some(wanted), Some(identity)) if library && *wanted == identity => identity,
            (Some(wanted), _) => {
                return Err(format!("{} is not the library {wanted}", self.current()))
            }
        };
        if metadata.library_version.is_none() {
            return Err(format!("library {identity} has no version"));
        }
        self.files.push((identity, bytes));
        Ok(())
    }

    /// Decides what to read next, or that all files are there.
    pub(crate) fn next(&mut self, program: &crate::linker::Program) -> crate::Result<Step> {
        if self.files.is_empty() {
            return Ok(Step::Read(self.path.clone()));
        }
        let mut known: std::collections::BTreeSet<String> = program.library_identities();
        let mut needed = Vec::new();
        for (identity, bytes) in &self.files {
            known.insert(identity.clone());
            let (_, _, metadata) = crate::binary::read_linking_metadata(bytes)?;
            needed.extend(metadata.dependencies);
            for (inner, bytes) in crate::binary::nxbf::contained_libraries(bytes)? {
                known.insert(inner);
                needed.extend(crate::binary::read_linking_metadata(&bytes)?.2.dependencies);
            }
        }
        match needed
            .into_iter()
            .find(|path| !known.contains(path) && !crate::embedded::contains(path))
        {
            None => Ok(Step::Link(std::mem::take(&mut self.files))),
            Some(identity) => {
                if self.files.len() >= MAX_FILES {
                    return Err("LoadLib reads at most 256 library files".into());
                }
                if !crate::valid_import_path(&identity) || crate::stdlib::reserved_path(&identity)
                {
                    return Err(format!("invalid library path: {identity}"));
                }
                let file = self.file_of(&identity);
                self.reading = Some(identity);
                Ok(Step::Read(file))
            }
        }
    }
}
