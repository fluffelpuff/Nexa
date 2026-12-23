//! Projects with a `nexa.toml`. `nexac build` compiles every dependency from source to a
//! static library (`.nxa`) and links what the project needs into its output, like C does
//! with `.a` files. Dependencies come from local paths and Git repositories; `nexa.lock`
//! records the commit of every Git dependency.

use nexa::{
    binary, embedded, static_link, stdlib, valid_import_path, valid_name, Language, LibraryVersion,
    Module, Result,
};
use nexa_compiler::compiler;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

const MANIFEST: &str = "nexa.toml";
const LOCKFILE: &str = "nexa.lock";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Program,
    Library,
    Static,
}

impl Kind {
    fn extension(self) -> &'static str {
        match self {
            Kind::Program => "nxb",
            Kind::Library => "nxdynlb",
            Kind::Static => "nxa",
        }
    }
}

/// What a Git dependency asks for.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Selector {
    Default,
    Tag(String),
    Branch(String),
    Rev(String),
}

impl Selector {
    fn describe(&self) -> String {
        match self {
            Selector::Default => "the default branch".into(),
            Selector::Tag(tag) => format!("tag {tag}"),
            Selector::Branch(branch) => format!("branch {branch}"),
            Selector::Rev(rev) => format!("commit {rev}"),
        }
    }
}

enum Source {
    Path(PathBuf),
    Git {
        url: String,
        selector: Selector,
        dir: Option<PathBuf>,
    },
}

/// One entry of `[dependencies]`.
struct Dependency {
    key: String,
    source: Source,
    /// The exact `project.version` the dependency must have.
    version: Option<LibraryVersion>,
    /// The name `@use` gives the library in this project.
    alias: Option<String>,
}

struct Manifest {
    dir: PathBuf,
    name: String,
    kind: Kind,
    version: Option<LibraryVersion>,
    sources: Vec<PathBuf>,
    dependencies: Vec<Dependency>,
    /// Bytes reserved for the program's dynamic data section.
    dynamic_data: Option<u64>,
}

/// What `nexac build` is asked for besides the project.
pub(super) struct BuildOptions<'a> {
    pub out: Option<&'a str>,
    pub definitions: &'a [String],
    pub disabled: &'a [String],
    /// Fail instead of changing `nexa.lock`.
    pub locked: bool,
    pub target: Option<&'a str>,
    pub standalone: bool,
}

/// The commit of each Git dependency, by address and selector.
type Lock = BTreeMap<(String, Selector), String>;

fn only_keys(table: &toml::Table, at: &str, allowed: &[&str]) -> Result<()> {
    match table.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(format!("unknown key {at}{key}")),
        None => Ok(()),
    }
}

fn string<'a>(table: &'a toml::Table, at: &str, key: &str) -> Result<Option<&'a str>> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(format!("{at}{key} must be a string")),
    }
}

fn parse_toml(text: &str) -> Result<toml::Table> {
    text.parse()
        .map_err(|e: toml::de::Error| e.to_string().trim().to_owned())
}

/// A path inside the project, without `..`.
fn inner_path(text: &str, what: &str) -> Result<PathBuf> {
    let path = PathBuf::from(text);
    let inside = path
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if text.is_empty() || !inside {
        return Err(format!(
            "{what} must be a relative path inside the project: {text}"
        ));
    }
    Ok(path)
}

fn check_url(url: &str) -> Result<()> {
    if url.is_empty()
        || url.starts_with('-')
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(format!("invalid git address: {url}"));
    }
    Ok(())
}

fn check_ref(name: &str) -> Result<String> {
    let invalid = name.is_empty()
        || name.starts_with(['-', '/', '.'])
        || name.ends_with(['/', '.'])
        || name.ends_with(".lock")
        || name.contains("..")
        || name.contains("//")
        || name.contains("@{")
        || name
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "~^:?*[\\".contains(c));
    if invalid {
        return Err(format!("invalid tag or branch name: {name}"));
    }
    Ok(name.to_owned())
}

fn check_commit(rev: &str) -> Result<String> {
    if matches!(rev.len(), 40 | 64) && rev.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(rev.to_ascii_lowercase())
    } else {
        Err(format!("expected a full commit hash: {rev}"))
    }
}

fn selector(table: &toml::Table, at: &str) -> Result<Selector> {
    let tag = string(table, at, "tag")?;
    let branch = string(table, at, "branch")?;
    let rev = string(table, at, "rev")?;
    Ok(match (tag, branch, rev) {
        (None, None, None) => Selector::Default,
        (Some(tag), None, None) => Selector::Tag(check_ref(tag)?),
        (None, Some(branch), None) => Selector::Branch(check_ref(branch)?),
        (None, None, Some(rev)) => Selector::Rev(check_commit(rev)?),
        _ => return Err("give only one of tag, branch and rev".into()),
    })
}

fn canonical(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// `path` with `.` and `..` resolved by its text alone.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn read_manifest(dir: &Path) -> Result<Manifest> {
    let path = dir.join(MANIFEST);
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_manifest(dir, &text).map_err(|e| format!("{}: {e}", path.display()))
}

fn parse_manifest(dir: &Path, text: &str) -> Result<Manifest> {
    let table = parse_toml(text)?;
    only_keys(&table, "", &["project", "dependencies"])?;
    let project = table
        .get("project")
        .ok_or("missing [project]")?
        .as_table()
        .ok_or("[project] must be a table")?;
    let at = "project.";
    only_keys(
        project,
        at,
        &["name", "type", "version", "sources", "dynamic-data"],
    )?;
    let kind = match string(project, at, "type")?.ok_or("missing project.type")? {
        "bin" => Kind::Program,
        "lib" => Kind::Library,
        "static" => Kind::Static,
        other => {
            return Err(format!(
                "project.type must be \"bin\", \"lib\" or \"static\", not \"{other}\""
            ))
        }
    };
    let name = string(project, at, "name")?
        .ok_or("missing project.name")?
        .to_owned();
    if kind == Kind::Program {
        if !valid_name(&name) {
            return Err(format!(
                "project.name of a program must consist of letters, digits and _: {name}"
            ));
        }
    } else if !valid_import_path(&name) || stdlib::reserved_path(&name) || embedded::contains(&name)
    {
        return Err(format!(
            "project.name of a library must be a free module path like vendor/name: {name}"
        ));
    }
    let version = string(project, at, "version")?
        .map(str::parse::<LibraryVersion>)
        .transpose()
        .map_err(|e| format!("project.version: {e}"))?;
    if kind != Kind::Program && version.is_none() {
        return Err("a library needs project.version".into());
    }
    let sources = match project.get("sources") {
        None => vec![PathBuf::from("src")],
        Some(toml::Value::Array(items)) => items
            .iter()
            .map(|item| {
                let text = item
                    .as_str()
                    .ok_or("project.sources must be a list of paths")?;
                inner_path(text, "every entry of project.sources")
            })
            .collect::<Result<_>>()?,
        Some(_) => return Err("project.sources must be a list of paths".into()),
    };
    let dynamic_data = match project.get("dynamic-data") {
        None => None,
        Some(value) => {
            let size = value
                .as_integer()
                .and_then(|n| u64::try_from(n).ok())
                .filter(|n| (1..=binary::dynamic_section::MAX_SIZE).contains(n))
                .ok_or_else(|| {
                    format!(
                        "project.dynamic-data must be a size from 1 to {} bytes",
                        binary::dynamic_section::MAX_SIZE
                    )
                })?;
            if kind != Kind::Program {
                return Err("project.dynamic-data is only valid for programs".into());
            }
            Some(size)
        }
    };
    let mut dependencies: Vec<Dependency> = Vec::new();
    if let Some(table) = table.get("dependencies") {
        let table = table.as_table().ok_or("[dependencies] must be a table")?;
        for (key, spec) in table {
            if !valid_name(key) {
                return Err(format!("invalid dependency name: {key}"));
            }
            let entry = dependency(key, spec).map_err(|e| format!("dependency {key}: {e}"))?;
            if let Some(alias) = &entry.alias {
                if dependencies.iter().any(|d| d.alias.as_ref() == Some(alias)) {
                    return Err(format!("dependency {key}: alias {alias} is used twice"));
                }
            }
            dependencies.push(entry);
        }
    }
    Ok(Manifest {
        dir: dir.to_path_buf(),
        name,
        kind,
        version,
        sources,
        dependencies,
        dynamic_data,
    })
}

fn dependency(key: &str, spec: &toml::Value) -> Result<Dependency> {
    let spec = match spec {
        toml::Value::Table(table) => table,
        toml::Value::String(_) => {
            return Err("there is no standard repository yet; give path or git".into())
        }
        _ => return Err("expected a table with path or git".into()),
    };
    let at = format!("dependencies.{key}.");
    only_keys(
        spec,
        &at,
        &[
            "path", "git", "tag", "branch", "rev", "dir", "link", "version", "alias",
        ],
    )?;
    let version = string(spec, &at, "version")?
        .map(str::parse::<LibraryVersion>)
        .transpose()
        .map_err(|e| format!("{at}version: {e}"))?;
    let alias = string(spec, &at, "alias")?.map(str::to_owned);
    if let Some(alias) = &alias {
        if !valid_name(alias)
            || alias == "_"
            || stdlib::reserved_path(alias)
            || stdlib::has_package(&format!("std/{alias}"))
        {
            return Err(format!(
                "alias {alias} is not a free name; std, core and the names of standard packages are reserved"
            ));
        }
    }
    let source = source(spec, &at)?;
    Ok(Dependency {
        key: key.to_owned(),
        source,
        version,
        alias,
    })
}

fn source(spec: &toml::Table, at: &str) -> Result<Source> {
    let at = at.to_owned();
    if let Some(link) = string(spec, &at, "link")? {
        if link != "static" {
            return Err(format!(
                "link = \"{link}\" is not supported; dependencies are linked statically"
            ));
        }
    }
    match (string(spec, &at, "path")?, string(spec, &at, "git")?) {
        (Some(path), None) => {
            if ["tag", "branch", "rev", "dir"]
                .iter()
                .any(|key| spec.contains_key(*key))
            {
                return Err("tag, branch, rev and dir belong to a git dependency".into());
            }
            if path.is_empty() {
                return Err("empty path".into());
            }
            Ok(Source::Path(PathBuf::from(path)))
        }
        (None, Some(url)) => {
            check_url(url)?;
            let dir = string(spec, &at, "dir")?
                .map(|dir| inner_path(dir, &format!("{at}dir")))
                .transpose()?;
            Ok(Source::Git {
                url: url.to_owned(),
                selector: selector(spec, &at)?,
                dir,
            })
        }
        (Some(_), Some(_)) => Err("give either path or git".into()),
        (None, None) => Err("missing path or git".into()),
    }
}

fn parse_lock(text: &str) -> Result<Lock> {
    let table = parse_toml(text)?;
    only_keys(&table, "", &["version", "git"])?;
    if table.get("version").and_then(toml::Value::as_integer) != Some(1) {
        return Err("unsupported lock file version".into());
    }
    let mut lock = Lock::new();
    let Some(entries) = table.get("git") else {
        return Ok(lock);
    };
    let entries = entries
        .as_array()
        .ok_or("git must be a list of [[git]] entries")?;
    for entry in entries {
        let entry = entry
            .as_table()
            .ok_or("git must be a list of [[git]] entries")?;
        only_keys(entry, "git.", &["url", "tag", "branch", "rev", "commit"])?;
        let url = string(entry, "git.", "url")?.ok_or("[[git]] without url")?;
        check_url(url)?;
        let selector = selector(entry, "git.")?;
        let commit =
            check_commit(string(entry, "git.", "commit")?.ok_or("[[git]] without commit")?)?;
        if lock.insert((url.to_owned(), selector), commit).is_some() {
            return Err(format!("{url} is locked twice"));
        }
    }
    Ok(lock)
}

fn format_lock(lock: &Lock) -> String {
    let quote = |text: &str| toml::Value::String(text.to_owned()).to_string();
    let mut out = String::from(
        "# Written by nexac build and nexac update. Do not edit by hand.\nversion = 1\n",
    );
    for ((url, selector), commit) in lock {
        out += &format!("\n[[git]]\nurl = {}\n", quote(url));
        match selector {
            Selector::Default => {}
            Selector::Tag(tag) => out += &format!("tag = {}\n", quote(tag)),
            Selector::Branch(branch) => out += &format!("branch = {}\n", quote(branch)),
            Selector::Rev(rev) => out += &format!("rev = {}\n", quote(rev)),
        }
        out += &format!("commit = {}\n", quote(commit));
    }
    out
}

/// Writes `bytes` to `path` through a temporary file, so that a failed write leaves no
/// half file behind.
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".part");
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, bytes).map_err(|e| format!("{}: {e}", temporary.display()))?;
    fs::rename(&temporary, path).map_err(|e| {
        let _ = fs::remove_file(&temporary);
        format!("{}: {e}", path.display())
    })
}

fn cache_dir() -> Result<PathBuf> {
    let dir = match std::env::var_os("NEXA_CACHE_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => {
            let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .ok_or("no home directory for the dependency cache; set NEXA_CACHE_DIR")?;
            PathBuf::from(home).join(".nexa").join("cache")
        }
    };
    if dir.is_absolute() {
        Ok(dir)
    } else {
        Ok(std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(dir))
    }
}

/// Runs `git`, never asking for input.
fn git(dir: Option<&Path>, args: &[&str]) -> Result<String> {
    let mut command = Command::new("git");
    if let Some(dir) = dir {
        command.arg("-C").arg(dir);
    }
    let output = command
        .args([
            "-c",
            "protocol.ext.allow=never",
            "-c",
            "advice.detachedHead=false",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("git dependencies need git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {}: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|_| "git printed no UTF-8".into())
}

/// The commit that `selector` names in the repository at `url` now.
fn remote_commit(url: &str, selector: &Selector) -> Result<String> {
    let refs = match selector {
        Selector::Rev(rev) => return Ok(rev.clone()),
        Selector::Default => vec!["HEAD".to_owned()],
        Selector::Tag(tag) => vec![format!("refs/tags/{tag}"), format!("refs/tags/{tag}^{{}}")],
        Selector::Branch(branch) => vec![format!("refs/heads/{branch}")],
    };
    let mut args = vec!["ls-remote", "--", url];
    args.extend(refs.iter().map(String::as_str));
    let listing = git(None, &args)?;
    let found: BTreeMap<&str, &str> = listing
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(hash, name)| (name, hash))
        .collect();
    // An annotated tag names a tag object; `^{}` is the commit it points to.
    let hash = refs
        .iter()
        .rev()
        .find_map(|name| found.get(name.as_str()))
        .ok_or_else(|| format!("{} not found in {url}", selector.describe()))?;
    check_commit(hash)
}

/// Checks that `dir` is the unchanged checkout of `commit`.
fn verify_checkout(dir: &Path, commit: &str) -> Result<()> {
    let head = git(Some(dir), &["rev-parse", "HEAD"])?;
    let status = git(
        Some(dir),
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignored",
        ],
    )?;
    if head.trim() != commit || !status.trim().is_empty() {
        return Err(format!(
            "{}: the cached copy of {commit} was changed; delete the directory to fetch it again",
            dir.display()
        ));
    }
    Ok(())
}

/// The checkout of `commit` from `url` in the cache, fetched if it is not there yet.
fn checkout(cache: &Path, url: &str, commit: &str) -> Result<PathBuf> {
    let root = cache.join("git");
    let target = root.join(commit);
    if target.exists() {
        verify_checkout(&target, commit)?;
        return canonical(&target);
    }
    fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    let temporary = root.join(format!(".{commit}.{}", std::process::id()));
    let _ = fs::remove_dir_all(&temporary);
    let fetched = (|| -> Result<()> {
        let path = temporary.to_str().ok_or("the cache path is not UTF-8")?;
        git(None, &["init", "-q", path])?;
        let shallow = git(
            Some(&temporary),
            &["fetch", "-q", "--depth", "1", "--", url, commit],
        );
        if shallow.is_err() {
            // Some servers hand out commits only by branch or tag.
            git(
                Some(&temporary),
                &[
                    "fetch",
                    "-q",
                    "--",
                    url,
                    "+refs/heads/*:refs/remotes/origin/*",
                    "+refs/tags/*:refs/tags/*",
                ],
            )?;
        }
        git(Some(&temporary), &["checkout", "-q", "--detach", commit])?;
        verify_checkout(&temporary, commit)
    })();
    if let Err(e) = fetched {
        let _ = fs::remove_dir_all(&temporary);
        return Err(e);
    }
    if fs::rename(&temporary, &target).is_err() {
        // Another build fetched it at the same time.
        let _ = fs::remove_dir_all(&temporary);
        verify_checkout(&target, commit)?;
    }
    canonical(&target)
}

struct Package {
    manifest: Manifest,
    dependencies: Vec<String>,
    location: PathBuf,
}

/// The `alias` of each dependency of `manifest`, mapped to the module path of the library;
/// `dependencies` lists those libraries in the same order as the manifest.
fn aliases(manifest: &Manifest, dependencies: &[String]) -> BTreeMap<String, String> {
    manifest
        .dependencies
        .iter()
        .zip(dependencies)
        .filter_map(|(d, identity)| Some((d.alias.clone()?, identity.clone())))
        .collect()
}

struct Resolver {
    locked: Lock,
    used: Lock,
    update: bool,
    /// `--locked`: every Git dependency must already be in `nexa.lock`.
    frozen: bool,
    cache: Option<PathBuf>,
    packages: BTreeMap<String, Package>,
    /// Every library after the libraries it uses.
    order: Vec<String>,
    visiting: Vec<String>,
}

impl Resolver {
    fn new(dir: &Path, update: bool) -> Result<Self> {
        let path = dir.join(LOCKFILE);
        let locked = match fs::read_to_string(&path) {
            _ if update => Lock::new(),
            Ok(text) => parse_lock(&text).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Lock::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        Ok(Self {
            locked,
            used: Lock::new(),
            update,
            frozen: false,
            cache: None,
            packages: BTreeMap::new(),
            order: Vec::new(),
            visiting: Vec::new(),
        })
    }

    fn commit(&mut self, url: &str, selector: &Selector) -> Result<String> {
        let key = (url.to_owned(), selector.clone());
        if let Some(commit) = self.used.get(&key) {
            return Ok(commit.clone());
        }
        let commit = match self.locked.get(&key) {
            Some(commit) if !self.update => commit.clone(),
            None if self.frozen => {
                return Err(format!(
                    "nexa.lock has no entry for {url} ({}); build without --locked to add it",
                    selector.describe()
                ))
            }
            _ => remote_commit(url, selector)?,
        };
        self.used.insert(key, commit.clone());
        Ok(commit)
    }

    fn checkout(&mut self, url: &str, commit: &str) -> Result<PathBuf> {
        if self.cache.is_none() {
            self.cache = Some(cache_dir()?);
        }
        checkout(self.cache.as_deref().unwrap(), url, commit)
    }

    /// Resolves the dependencies of `manifest`. A project inside a Git checkout may only
    /// use paths inside `confine`.
    fn dependencies(&mut self, manifest: &Manifest, confine: Option<&Path>) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for Dependency {
            key,
            source,
            version,
            ..
        } in &manifest.dependencies
        {
            let at = |e: String| {
                format!(
                    "{}: dependency {key}: {e}",
                    manifest.dir.join(MANIFEST).display()
                )
            };
            let (dir, inner_confine) = match source {
                Source::Path(path) => {
                    let outside = |dir: &Path| confine.is_some_and(|root| !dir.starts_with(root));
                    if outside(&lexical(&manifest.dir.join(path))) {
                        return Err(at(format!("{} is outside the repository", path.display())));
                    }
                    // Links could lead out of it as well.
                    let dir = canonical(&manifest.dir.join(path)).map_err(at)?;
                    if outside(&dir) {
                        return Err(at(format!("{} is outside the repository", path.display())));
                    }
                    (dir, confine.map(Path::to_path_buf))
                }
                Source::Git { url, selector, dir } => {
                    let commit = self.commit(url, selector).map_err(at)?;
                    let checkout = self.checkout(url, &commit).map_err(at)?;
                    let inner = match dir {
                        Some(dir) => canonical(&checkout.join(dir)).map_err(at)?,
                        None => checkout.clone(),
                    };
                    if !inner.starts_with(&checkout) {
                        return Err(at("dir leaves the repository".into()));
                    }
                    (inner, Some(checkout))
                }
            };
            let identity = self.package(dir, inner_confine)?;
            if let Some(wanted) = version {
                let found = self.packages[&identity].manifest.version;
                if found != Some(*wanted) {
                    return Err(at(format!(
                        "version {wanted} is required, but {identity} has version {}",
                        found.map_or_else(|| "none".to_owned(), |v| v.to_string())
                    )));
                }
            }
            out.push(identity);
        }
        Ok(out)
    }

    fn package(&mut self, dir: PathBuf, confine: Option<PathBuf>) -> Result<String> {
        let manifest = read_manifest(&dir)?;
        if manifest.kind == Kind::Program {
            return Err(format!(
                "{}: a program cannot be a dependency",
                dir.join(MANIFEST).display()
            ));
        }
        let identity = manifest.name.clone();
        if let Some(start) = self.visiting.iter().position(|known| *known == identity) {
            let mut cycle = self.visiting[start..].to_vec();
            cycle.push(identity);
            return Err(format!("dependency cycle: {}", cycle.join(" -> ")));
        }
        if let Some(known) = self.packages.get(&identity) {
            if known.location == dir {
                return Ok(identity);
            }
            return Err(format!(
                "library {identity} comes from both {} and {}",
                known.location.display(),
                dir.display()
            ));
        }
        self.visiting.push(identity.clone());
        let dependencies = self.dependencies(&manifest, confine.as_deref());
        self.visiting.pop();
        let dependencies = dependencies?;
        self.order.push(identity.clone());
        self.packages.insert(
            identity.clone(),
            Package {
                manifest,
                dependencies,
                location: dir,
            },
        );
        Ok(identity)
    }

    /// Resolves everything the project in `root` uses and returns its direct dependencies.
    fn resolve(&mut self, root: &Manifest) -> Result<Vec<String>> {
        if root.kind != Kind::Program {
            self.visiting.push(root.name.clone());
        }
        let direct = self.dependencies(root, None);
        self.visiting.clear();
        direct
    }

    /// Writes the lock file if it changed. Entries nothing uses any more are dropped.
    /// With `--locked` a change is an error instead.
    fn save(&self, dir: &Path) -> Result<()> {
        let path = dir.join(LOCKFILE);
        let text = format_lock(&self.used);
        match fs::read_to_string(&path) {
            Ok(old) if old == text => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && self.used.is_empty() => Ok(()),
            _ if self.frozen => Err(format!(
                "{} would change; build without --locked to update it",
                path.display()
            )),
            _ => write(&path, text.as_bytes()),
        }
    }
}

/// The `.nxsh` or `.nxpp` files of a project, sorted, and their language.
fn sources(manifest: &Manifest) -> Result<(Vec<PathBuf>, Language)> {
    fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if kind.is_dir() {
                collect(&path, out)?;
            } else if kind.is_file()
                && matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("nxsh" | "nxpp")
                )
            {
                out.push(path);
            }
        }
        Ok(())
    }
    let root = canonical(&manifest.dir)?;
    let mut files = Vec::new();
    for entry in &manifest.sources {
        let path = canonical(&manifest.dir.join(entry))?;
        if !path.starts_with(&root) {
            return Err(format!("{} leaves the project", entry.display()));
        }
        if path.is_dir() {
            collect(&path, &mut files)?;
        } else {
            files.push(path);
        }
    }
    files.sort();
    files.dedup();
    let mut language = None;
    for file in &files {
        let profile = match file.extension().and_then(|e| e.to_str()) {
            Some("nxpp") => Language::PlusPlus,
            Some("nxsh") => Language::Sharp,
            _ => {
                return Err(format!(
                    "{}: nexac build compiles .nxsh and .nxpp sources",
                    file.display()
                ))
            }
        };
        if language.is_some_and(|previous| previous != profile) {
            return Err(format!(
                "{}: cannot mix NX# and NX++ source files in one project",
                manifest.dir.display()
            ));
        }
        language = Some(profile);
    }
    let language =
        language.ok_or_else(|| format!("{}: no .nxsh or .nxpp sources", manifest.dir.display()))?;
    Ok((files, language))
}

fn compile(
    manifest: &Manifest,
    libraries: &[(String, Vec<u8>)],
    definitions: &[String],
    disabled: &[String],
    wasm: bool,
    aliases: &BTreeMap<String, String>,
) -> Result<Module> {
    let (files, language) = sources(manifest)?;
    let names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
    let texts = files
        .iter()
        .map(|f| fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display())))
        .collect::<Result<Vec<_>>>()?;
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let directories: Vec<PathBuf> = files
        .iter()
        .map(|f| f.parent().unwrap_or(Path::new(".")).to_path_buf())
        .collect();
    let library = manifest.kind != Kind::Program;
    let compiled = compiler::compile_project(
        &refs,
        library,
        library.then_some(manifest.name.as_str()),
        libraries,
        language,
        manifest.version,
        definitions,
        &directories,
        disabled,
        wasm,
        aliases,
    );
    compiled.map_err(|e| compiler::name_sources(&e, &names))
}

/// The libraries `direct` uses, directly or not, as NXBF.
fn closure(
    packages: &BTreeMap<String, Package>,
    direct: &[String],
    compiled: &BTreeMap<String, Vec<u8>>,
) -> Vec<(String, Vec<u8>)> {
    let mut seen = BTreeSet::new();
    let mut pending = direct.to_vec();
    while let Some(identity) = pending.pop() {
        if seen.insert(identity.clone()) {
            pending.extend(packages[&identity].dependencies.iter().cloned());
        }
    }
    seen.into_iter()
        .map(|identity| {
            let bytes = compiled[&identity].clone();
            (identity, bytes)
        })
        .collect()
}

/// Fetches the dependencies of the project in `dir` again and writes `nexa.lock` anew.
pub(super) fn update(dir: &Path) -> Result<()> {
    let dir = canonical(dir)?;
    let root = read_manifest(&dir)?;
    let mut resolver = Resolver::new(&dir, true)?;
    resolver.resolve(&root)?;
    resolver.save(&dir)
}

/// Builds the project in `dir`: every dependency becomes a static library in
/// `build/deps`, and the project's output gets what it needs from them. Returns the path
/// of the output, `build/NAME.nxb`, `.nxdynlb` or `.nxa` unless `out` names another; a
/// standalone executable is `build/NAME`, with `.exe` for Windows.
pub(super) fn build(dir: &Path, options: &BuildOptions) -> Result<PathBuf> {
    let given = dir;
    let dir = canonical(dir)?;
    let root = read_manifest(&dir)?;
    let wasm = options.target == Some("wasm32-unknown-unknown");
    if options.standalone && (options.target.is_none() || wasm || root.kind != Kind::Program) {
        return Err("--standalone needs --target TARGET and a project of type bin".into());
    }
    if !options.standalone && options.target.is_some() && !wasm {
        return Err("--target other than wasm32-unknown-unknown needs --standalone".into());
    }
    let name = root.name.rsplit('/').next().unwrap_or(&root.name);
    let output = match options.out {
        Some(out) => PathBuf::from(out),
        None if options.standalone => {
            let windows = options.target.is_some_and(|t| t.contains("windows"));
            given.join("build").join(if windows {
                format!("{name}.exe")
            } else {
                name.to_owned()
            })
        }
        None => given
            .join("build")
            .join(format!("{name}.{}", root.kind.extension())),
    };
    if !options.standalone
        && output.extension().and_then(|e| e.to_str()) != Some(root.kind.extension())
    {
        return Err(format!("output must end in .{}", root.kind.extension()));
    }
    let mut resolver = Resolver::new(&dir, false)?;
    resolver.frozen = options.locked;
    let direct = resolver.resolve(&root)?;
    resolver.save(&dir)?;
    // Dependencies are inside the output, so they are no dynamic libraries.
    let inner: Vec<String> = options
        .disabled
        .iter()
        .filter(|name| *name != "dynlibs")
        .cloned()
        .collect();
    let mut compiled = BTreeMap::new();
    for identity in &resolver.order {
        let package = &resolver.packages[identity];
        let libraries = closure(&resolver.packages, &package.dependencies, &compiled);
        let module = compile(
            &package.manifest,
            &libraries,
            &[],
            &inner,
            wasm,
            &aliases(&package.manifest, &package.dependencies),
        )
        .map_err(|e| format!("{identity}: {e}"))?;
        let archive = static_link::encode_archive(&module)?;
        let file = format!("{}.nxa", identity.replace('/', "."));
        write(&dir.join("build").join("deps").join(file), &archive)?;
        compiled.insert(identity.clone(), static_link::decode_archive(&archive)?.1);
    }
    let libraries = closure(&resolver.packages, &direct, &compiled);
    let checked = if root.kind == Kind::Program && !libraries.is_empty() {
        &inner
    } else {
        options.disabled
    };
    let mut module = compile(
        &root,
        &libraries,
        options.definitions,
        checked,
        wasm,
        &aliases(&root, &direct),
    )?;
    module.execution.disabled_features = compiler::compiler_profile(options.disabled)?;
    let bytes = match root.kind {
        // Like an `.a` file in C, a static library holds only itself.
        Kind::Static => static_link::encode_archive(&module)?,
        _ if libraries.is_empty() => binary::nxbf::encode_module(&module)?,
        _ => {
            let all = libraries.iter().map(|(path, _)| path.clone()).collect();
            static_link::link(&module, &libraries, &all)?
        }
    };
    let bytes = match root.dynamic_data {
        Some(size) => binary::dynamic_section::enable(&bytes, size)?,
        None => bytes,
    };
    let bytes = match options.target.filter(|_| options.standalone) {
        Some(target) => super::standalone_elf::compile(target, &bytes, &[])?,
        None => bytes,
    };
    write(&output, &bytes)?;
    #[cfg(unix)]
    if options.standalone {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&output, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("{}: {e}", output.display()))?;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests_are_checked() {
        let dir = Path::new(".");
        let ok = "[project]\nname = \"demo/math\"\ntype = \"lib\"\nversion = \"1.2.0\"\n[dependencies]\nbase = { path = \"../base\" }\nparser = { git = \"https://example.com/p.git\", tag = \"v2.0.0\", dir = \"lib\" }\n";
        let m = parse_manifest(dir, ok).unwrap();
        assert!(m.kind == Kind::Library && m.dependencies.len() == 2);
        let bad = |text: &str, expected: &str| {
            let error = parse_manifest(dir, text).err().unwrap();
            assert!(error.contains(expected), "{error}");
        };
        bad("[project]\nname = \"app\"\n", "missing project.type");
        let m = parse_manifest(
            dir,
            "[project]\nname = \"app\"\ntype = \"bin\"\ndynamic-data = 4096\n",
        )
        .unwrap();
        assert_eq!(m.dynamic_data, Some(4096));
        bad(
            "[project]\nname = \"app\"\ntype = \"bin\"\ndynamic-data = 70000\n",
            "project.dynamic-data must be",
        );
        bad(
            "[project]\nname = \"a/b\"\ntype = \"lib\"\nversion = \"1.0.0\"\ndynamic-data = 8\n",
            "only valid for programs",
        );
        bad(
            "[project]\nname = \"app\"\ntype = \"exe\"\n",
            "project.type",
        );
        bad("[project]\nname = \"a/b\"\ntype = \"bin\"\n", "letters");
        bad(
            "[project]\nname = \"std/x\"\ntype = \"lib\"\nversion = \"1.0.0\"\n",
            "free module path",
        );
        bad(
            "[project]\nname = \"a/b\"\ntype = \"lib\"\n",
            "project.version",
        );
        bad(
            "[project]\nname = \"app\"\ntype = \"bin\"\nextra = 1\n",
            "unknown key project.extra",
        );
        bad(
            "[project]\nname = \"app\"\ntype = \"bin\"\nsources = [\"../x\"]\n",
            "inside the project",
        );
        bad(
            "[project]\nname = \"app\"\ntype = \"bin\"\nname = \"x\"\n",
            "duplicate",
        );
        let dep = |spec: &str| {
            format!("[project]\nname = \"app\"\ntype = \"bin\"\n[dependencies]\nd = {spec}\n")
        };
        bad(&dep("\"1.0\""), "standard repository");
        bad(&dep("{ path = \"a\", git = \"b\" }"), "either path or git");
        bad(
            &dep("{ git = \"b\", tag = \"x\", branch = \"y\" }"),
            "only one of",
        );
        bad(&dep("{ git = \"b\", rev = \"abc\" }"), "full commit hash");
        bad(&dep("{ git = \"-u\" }"), "invalid git address");
        bad(&dep("{ git = \"b\", tag = \"-x\" }"), "invalid tag");
        bad(&dep("{ path = \"a\", tag = \"x\" }"), "belong to a git");
        bad(
            &dep("{ git = \"b\", dir = \"../x\" }"),
            "inside the project",
        );
        bad(&dep("{ path = \"a\", link = \"dynamic\" }"), "statically");
        bad(
            &dep("{ path = \"a\", version = \"1\" }"),
            "dependencies.d.version",
        );
        bad(&dep("{ path = \"a\", alias = \"std\" }"), "not a free name");
        bad(&dep("{ path = \"a\", alias = \"fs\" }"), "not a free name");
        bad(&dep("{ path = \"a\", alias = \"a/b\" }"), "not a free name");
        bad(
            "[project]\nname = \"app\"\ntype = \"bin\"\n[dependencies]\nx = { path = \"a\", alias = \"u\" }\ny = { path = \"b\", alias = \"u\" }\n",
            "used twice",
        );
        let m = parse_manifest(
            dir,
            &dep("{ path = \"a\", version = \"1.2.0\", alias = \"u\" }"),
        )
        .unwrap();
        assert!(m.dependencies[0].alias.as_deref() == Some("u"));
        assert!(m.dependencies[0].version == Some("1.2.0".parse().unwrap()));
    }

    #[test]
    fn lock_files_round_trip() {
        let mut lock = Lock::new();
        let commit = "a".repeat(40);
        lock.insert(
            ("https://x/\"q\".git".into(), Selector::Tag("v1".into())),
            commit.clone(),
        );
        lock.insert(("file:///r".into(), Selector::Default), commit.clone());
        lock.insert(
            ("file:///r".into(), Selector::Branch("main".into())),
            commit,
        );
        let text = format_lock(&lock);
        assert!(parse_lock(&text).unwrap() == lock);
        assert!(parse_lock("version = 2\n").is_err());
        assert!(parse_lock("version = 1\n[[git]]\nurl = \"x\"\ncommit = \"zz\"\n").is_err());
    }
}
