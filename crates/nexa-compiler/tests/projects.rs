//! `nexac build` with a `nexa.toml`: dependencies from paths and Git repositories are
//! compiled to static libraries and only their needed parts end up in the output.
#![cfg(all(
    feature = "compiler-cli",
    not(any(feature = "without-dynlibs", feature = "without-int"))
))]

use nexa::{binary::nxbf, static_link};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "nexa-projects-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }
    fn file(&self, name: &str, data: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, data).unwrap();
        path
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const BASE: &str =
    "export fn Double(int n) int {\n\treturn n * 2;\n}\nexport fn Unused() int {\n\treturn 1;\n}\n";
const MATH: &str = "@use demo::base\nexport fn Four(int n) int {\n\treturn base::Double(base::Double(n));\n}\nexport fn Spare() int {\n\treturn 3;\n}\n";
const APP: &str =
    "@use demo::math\nfn Main() {}\nexport fn Run() int {\n\treturn math::Four(10);\n}\n";

fn library(name: &str, kind: &str, dependencies: &str) -> String {
    format!("[project]\nname = \"{name}\"\ntype = \"{kind}\"\nversion = \"1.0.0\"\n\n[dependencies]\n{dependencies}")
}

fn program(dependencies: &str) -> String {
    format!("[project]\nname = \"app\"\ntype = \"bin\"\n\n[dependencies]\n{dependencies}")
}

fn nexac(cache: &Path, args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nexac"))
        .args(args)
        .arg(dir)
        .env("NEXA_CACHE_DIR", cache)
        .output()
        .unwrap()
}

fn build(cache: &Path, dir: &Path) -> Vec<u8> {
    let output = nexac(cache, &["build"], dir);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = String::from_utf8(output.stdout).unwrap();
    fs::read(path.trim()).unwrap()
}

fn refused(cache: &Path, dir: &Path) -> String {
    let output = nexac(cache, &["build"], dir);
    assert!(!output.status.success());
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The function names of every library inside `bytes`.
fn contained(bytes: &[u8]) -> Vec<(String, Vec<String>)> {
    let (_, libs) = nxbf::decode_with_libraries(bytes).unwrap();
    libs.into_iter()
        .map(|(path, m)| {
            let mut names: Vec<_> = m.functions.into_iter().map(|f| f.name).collect();
            names.sort();
            (path, names)
        })
        .collect()
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Nexa",
            "-c",
            "user.email=nexa@example.invalid",
        ])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn path_dependencies_become_static_libraries() {
    let s = Scratch::new();
    s.file("base/nexa.toml", &library("demo/base", "static", ""));
    s.file("base/src/Base.nxpp", BASE);
    s.file(
        "math/nexa.toml",
        &library("demo/math", "lib", "base = { path = \"../base\" }\n"),
    );
    s.file("math/src/Math.nxpp", MATH);
    s.file("app/nexa.toml", &program("math = { path = \"../math\" }\n"));
    s.file("app/src/Main.nxpp", APP);
    let cache = s.0.join("cache");
    let app = build(&cache, &s.0.join("app"));
    // Only what `Run` reaches, as with an `.a` file in C.
    assert_eq!(
        contained(&app),
        [
            ("demo/base".to_owned(), vec!["Double".to_owned()]),
            ("demo/math".to_owned(), vec!["Four".to_owned()]),
        ]
    );
    // Each dependency was compiled to a static library first.
    for name in ["demo.base", "demo.math"] {
        let archive = fs::read(s.0.join(format!("app/build/deps/{name}.nxa"))).unwrap();
        static_link::decode_archive(&archive).unwrap();
    }
    assert!(!s.0.join("app/nexa.lock").exists());
    assert!(!cache.exists());
    // A dynamic library gets the parts its own functions reach.
    let math = build(&cache, &s.0.join("math"));
    assert!(s.0.join("math/build/math.nxdynlb").exists());
    assert_eq!(
        contained(&math),
        [("demo/base".to_owned(), vec!["Double".to_owned()])]
    );
    // A static library holds only itself.
    let base = build(&cache, &s.0.join("base"));
    assert!(s.0.join("base/build/base.nxa").exists());
    static_link::decode_archive(&base).unwrap();
    // A second build replaces the output.
    build(&cache, &s.0.join("app"));
}

#[test]
fn broken_projects_are_refused() {
    let s = Scratch::new();
    let cache = s.0.join("cache");
    s.file(
        "a/nexa.toml",
        &library("demo/a", "static", "b = { path = \"../b\" }\n"),
    );
    s.file("a/src/A.nxpp", "export fn A() {}\n");
    s.file(
        "b/nexa.toml",
        &library("demo/b", "static", "a = { path = \"../a\" }\n"),
    );
    s.file("b/src/B.nxpp", "export fn B() {}\n");
    s.file("cycle/nexa.toml", &program("a = { path = \"../a\" }\n"));
    s.file("cycle/src/Main.nxpp", "fn Main() {}\n");
    let error = refused(&cache, &s.0.join("cycle"));
    assert!(
        error.contains("dependency cycle: demo/a -> demo/b -> demo/a"),
        "{error}"
    );
    // One library from two places.
    s.file("x1/nexa.toml", &library("demo/x", "static", ""));
    s.file("x1/src/X.nxpp", "export fn X() {}\n");
    s.file("x2/nexa.toml", &library("demo/x", "static", ""));
    s.file("x2/src/X.nxpp", "export fn X() {}\n");
    s.file(
        "twice/nexa.toml",
        &program("one = { path = \"../x1\" }\ntwo = { path = \"../x2\" }\n"),
    );
    s.file("twice/src/Main.nxpp", "fn Main() {}\n");
    let error = refused(&cache, &s.0.join("twice"));
    assert!(error.contains("library demo/x comes from both"), "{error}");
    // A program is no dependency, a missing project is an error.
    s.file(
        "uses-app/nexa.toml",
        &program("app = { path = \"../cycle\" }\n"),
    );
    s.file("uses-app/src/Main.nxpp", "fn Main() {}\n");
    let error = refused(&cache, &s.0.join("uses-app"));
    assert!(
        error.contains("a program cannot be a dependency"),
        "{error}"
    );
    s.file(
        "missing/nexa.toml",
        &program("gone = { path = \"../gone\" }\n"),
    );
    s.file("missing/src/Main.nxpp", "fn Main() {}\n");
    let error = refused(&cache, &s.0.join("missing"));
    assert!(error.contains("dependency gone"), "{error}");
    // Errors in a dependency name it.
    s.file("bad/nexa.toml", &library("demo/bad", "static", ""));
    s.file(
        "bad/src/Bad.nxpp",
        "export fn Bad() int {\n\treturn missing;\n}\n",
    );
    s.file(
        "uses-bad/nexa.toml",
        &program("bad = { path = \"../bad\" }\n"),
    );
    s.file("uses-bad/src/Main.nxpp", "fn Main() {}\n");
    let error = refused(&cache, &s.0.join("uses-bad"));
    assert!(
        error.contains("demo/bad:") && error.contains("Bad.nxpp"),
        "{error}"
    );
    // Build options belong in nexa.toml.
    let output = Command::new(env!("CARGO_BIN_EXE_nexac"))
        .args(["build", "--library"])
        .arg(s.0.join("cycle"))
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("from nexa.toml"));
}

#[test]
fn git_dependencies_are_locked() {
    let s = Scratch::new();
    let cache = s.0.join("cache");
    let repo = s.0.join("repo");
    s.file("repo/base/nexa.toml", &library("demo/base", "static", ""));
    s.file("repo/base/src/Base.nxpp", BASE);
    s.file(
        "repo/math/nexa.toml",
        &library("demo/math", "lib", "base = { path = \"../base\" }\n"),
    );
    s.file("repo/math/src/Math.nxpp", MATH);
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    git(&repo, &["tag", "-a", "v1", "-m", "v1"]);
    let first = git(&repo, &["rev-parse", "HEAD"]);
    let url = repo.to_str().unwrap();
    s.file(
        "app/nexa.toml",
        &program(&format!(
            "math = {{ git = \"{url}\", branch = \"main\", dir = \"math\" }}\n"
        )),
    );
    s.file("app/src/Main.nxpp", APP);
    let app = s.0.join("app");
    build(&cache, &app);
    let lock = fs::read_to_string(app.join("nexa.lock")).unwrap();
    assert!(lock.contains(&format!("commit = \"{first}\"")), "{lock}");
    assert!(cache
        .join("git")
        .join(&first)
        .join("math/nexa.toml")
        .exists());
    // The branch moves on, the build stays at the locked commit.
    s.file(
        "repo/math/src/Math.nxpp",
        &MATH
            .replace("base::Double(base::Double(n))", "base::Double(n) + Extra()")
            .replace(
                "export fn Spare",
                "fn Extra() int {\n\treturn 1;\n}\nexport fn Spare",
            ),
    );
    git(&repo, &["commit", "-q", "-am", "second"]);
    let second = git(&repo, &["rev-parse", "HEAD"]);
    let names = |bytes: &[u8]| contained(bytes)[1].1.clone();
    assert_eq!(names(&build(&cache, &app)), ["Four"]);
    assert_eq!(fs::read_to_string(app.join("nexa.lock")).unwrap(), lock);
    // `nexac update` takes the new commit.
    let output = nexac(&cache, &["update"], &app);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let updated = fs::read_to_string(app.join("nexa.lock")).unwrap();
    assert!(
        updated.contains(&format!("commit = \"{second}\"")),
        "{updated}"
    );
    assert_eq!(names(&build(&cache, &app)), ["Extra", "Four"]);
    // A tag and a fixed commit select the first version again.
    for selector in ["tag = \"v1\"".to_owned(), format!("rev = \"{first}\"")] {
        s.file(
            "app/nexa.toml",
            &program(&format!(
                "math = {{ git = \"{url}\", {selector}, dir = \"math\" }}\n"
            )),
        );
        assert_eq!(names(&build(&cache, &app)), ["Four"]);
        let lock = fs::read_to_string(app.join("nexa.lock")).unwrap();
        assert!(lock.contains(&format!("commit = \"{first}\"")) && !lock.contains(&second));
    }
    // A changed copy in the cache is refused, not used.
    fs::write(
        cache.join("git").join(&first).join("math/src/Extra.nxpp"),
        "x",
    )
    .unwrap();
    let error = refused(&cache, &app);
    assert!(error.contains("was changed"), "{error}");
    // A missing tag and a path out of the repository are errors.
    s.file(
        "app/nexa.toml",
        &program(&format!("math = {{ git = \"{url}\", tag = \"v9\" }}\n")),
    );
    let error = refused(&cache, &app);
    assert!(error.contains("tag v9 not found"), "{error}");
    s.file("outside/nexa.toml", &library("demo/outside", "static", ""));
    s.file("outside/src/O.nxpp", "export fn O() {}\n");
    s.file(
        "repo/escape/nexa.toml",
        &library(
            "demo/escape",
            "static",
            "o = { path = \"../../outside\" }\n",
        ),
    );
    s.file("repo/escape/src/E.nxpp", "export fn E() {}\n");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "escape"]);
    s.file(
        "app/nexa.toml",
        &program(&format!("e = {{ git = \"{url}\", dir = \"escape\" }}\n")),
    );
    let error = refused(&cache, &app);
    assert!(error.contains("outside the repository"), "{error}");
}
