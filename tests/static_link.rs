//! Libraries inside a program or another library: same behavior as external ones,
//! without external files and without unused functions.
#![cfg(all(
    feature = "runtime",
    not(feature = "without-int"),
    not(feature = "without-dynlibs")
))]
use nexa::{
    binary::{self, nxbf},
    linker::{self, Program},
    static_link,
    vm::{HostCapabilities, Limits, Vm},
    *,
};
use nexa_compiler::compiler;
use std::collections::BTreeSet;

type Libraries = Vec<(String, Vec<u8>)>;

fn module(source: &str, path: Option<&str>, libs: &Libraries) -> Module {
    let libs = linker::with_contained(libs).unwrap();
    let registry = contracts::Registry::default();
    let language = Language::PlusPlus;
    compiler::compile_named_for_language(
        &[source],
        path.is_some(),
        path,
        &libs,
        &registry,
        language,
    )
    .unwrap()
}

/// Links `source` with all of `contained` inside it.
fn build(source: &str, path: Option<&str>, libs: &Libraries, contained: &[&str]) -> Vec<u8> {
    static_link::link(&module(source, path, libs), libs, &names(contained)).unwrap()
}

fn names(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|p| (*p).to_owned()).collect()
}

fn library(path: &str, source: &str, libs: &Libraries, contained: &[&str]) -> (String, Vec<u8>) {
    (path.into(), build(source, Some(path), libs, contained))
}

fn vm(bytes: &[u8], libs: &[(String, Vec<u8>)]) -> Vm {
    Vm::new(Program::link(bytes, libs).unwrap(), Limits::default()).unwrap()
}

fn int(vm: &mut Vm, name: &str) -> i64 {
    match vm.invoke(name, &[]).unwrap() {
        Some(Value::Int(n)) => n,
        other => panic!("{name}: {other:?}"),
    }
}

/// The function names of each contained library.
fn functions(bytes: &[u8]) -> Vec<(String, Vec<String>)> {
    let (_, libs) = nxbf::decode_with_libraries(bytes).unwrap();
    libs.into_iter()
        .map(|(path, m)| (path, m.functions.into_iter().map(|f| f.name).collect()))
        .collect()
}

fn has(bytes: &[u8], path: &str, name: &str) -> bool {
    functions(bytes)
        .iter()
        .any(|(p, names)| p == path && names.iter().any(|n| n == name))
}

const BASE: &str = "state int calls = 0;\nexport fn Twice(int n) int {\n\tcalls++;\n\treturn helper(n);\n}\nfn helper(int n) int {\n\treturn n * 2;\n}\nexport fn Calls() int {\n\treturn calls;\n}\nexport fn Unused() int {\n\treturn hidden();\n}\nfn hidden() int {\n\treturn 7;\n}\n";
const MIDDLE: &str = "@use demo::base\nexport fn Four(int n) int {\n\treturn base::Twice(base::Twice(n));\n}\nexport fn Other() int {\n\treturn base::Unused();\n}\n";
const APP: &str = "@use demo::base\n@use demo::middle\nfn Main() {}\nexport fn Run() int {\n\treturn middle::Four(10) + base::Twice(1);\n}\nexport fn Calls() int {\n\treturn base::Calls();\n}\n";

fn base() -> (String, Vec<u8>) {
    library("demo/base", BASE, &vec![], &[])
}

#[test]
fn a_program_runs_without_files_and_without_unused_functions() {
    let libs = vec![
        base(),
        library("demo/middle", MIDDLE, &vec![base()], &[]),
        library("demo/idle", "export fn F() {}\n", &vec![], &[]),
    ];
    let dynamic = build(APP, None, &libs, &[]);
    let fixed = build(APP, None, &libs, &["demo/base", "demo/middle", "demo/idle"]);
    assert!(Program::link(&dynamic, &[]).is_err());
    let mut outside = vm(&dynamic, &libs);
    let mut inside = vm(&fixed, &[]);
    // Both users of `base` share its state, as they do with external libraries.
    for name in ["Run", "Calls", "Run", "Calls"] {
        assert_eq!(int(&mut inside, name), int(&mut outside, name));
    }
    assert_eq!(int(&mut inside, "Calls"), 6);
    for (path, name, kept) in [
        ("demo/base", "Twice", true),
        ("demo/base", "helper", true),
        ("demo/base", "Unused", false),
        ("demo/base", "hidden", false),
        ("demo/middle", "Four", true),
        ("demo/middle", "Other", false),
    ] {
        assert_eq!(has(&fixed, path, name), kept, "{path}.{name}");
    }
    assert_eq!(functions(&fixed).len(), 2);
}

#[test]
fn a_program_without_contained_libraries_keeps_its_bytes() {
    let libs = vec![base()];
    let source =
        "@use demo::base\nfn Main() {}\nexport fn Run() int {\n\treturn base::Twice(1);\n}\n";
    let plain = binary::encode(&module(source, None, &libs)).unwrap();
    assert_eq!(build(source, None, &libs, &[]), plain);
    assert!(!nxbf::decode(&plain)
        .unwrap()
        .sections
        .contains_key(nxbf::LIBS));
}

#[test]
fn a_library_that_only_unused_functions_need_disappears() {
    let libs = vec![base(), library("demo/middle", MIDDLE, &vec![base()], &[])];
    let extra = "@use demo::middle\nexport fn One() int {\n\treturn 1;\n}\nexport fn Big() int {\n\treturn middle::Four(1);\n}\n";
    let mut all = libs.clone();
    all.push(library("demo/extra", extra, &libs, &[]));
    let source =
        "@use demo::extra\nfn Main() {}\nexport fn Run() int {\n\treturn extra::One();\n}\n";
    let bytes = build(
        source,
        None,
        &all,
        &["demo/base", "demo/middle", "demo/extra"],
    );
    assert_eq!(
        functions(&bytes),
        [("demo/extra".to_owned(), vec!["One".to_owned()])]
    );
    assert_eq!(int(&mut vm(&bytes, &[]), "Run"), 1);
}

#[test]
fn a_dynamic_library_contains_only_what_it_needs() {
    let middle = library("demo/middle", MIDDLE, &vec![base()], &["demo/base"]);
    // Like a C linker with an `.a` file: only what the library's functions reach.
    assert!(has(&middle.1, "demo/base", "hidden"));
    assert!(has(&middle.1, "demo/base", "Twice"));
    assert!(!has(&middle.1, "demo/base", "Calls"));
    let source =
        "@use demo::middle\nfn Main() {}\nexport fn Run() int {\n\treturn middle::Four(10);\n}\n";
    let libs = vec![middle.clone()];
    // No separate file for `base`.
    let dynamic = build(source, None, &libs, &[]);
    assert!(functions(&dynamic).is_empty());
    assert_eq!(int(&mut vm(&dynamic, &libs), "Run"), 40);
    // Taken into a program, the inner library comes along and loses more.
    let fixed = build(source, None, &libs, &["demo/middle"]);
    assert_eq!(int(&mut vm(&fixed, &[]), "Run"), 40);
    assert!(!has(&fixed, "demo/base", "hidden"));
    // Nested once more, all of them end up side by side.
    let outer = "@use demo::middle\nexport fn Eight() int {\n\treturn middle::Four(2);\n}\n";
    let outer = library("demo/outer", outer, &vec![middle], &["demo/middle"]);
    assert!(!has(&outer.1, "demo/middle", "Other"));
    let source =
        "@use demo::outer\nfn Main() {}\nexport fn Run() int {\n\treturn outer::Eight();\n}\n";
    let libs = vec![outer];
    let dynamic = build(source, None, &libs, &[]);
    assert_eq!(int(&mut vm(&dynamic, &libs), "Run"), 8);
}

#[test]
fn libraries_with_different_parts_of_one_static_library_are_refused() {
    let middle = library("demo/middle", MIDDLE, &vec![base()], &["demo/base"]);
    let second = "@use demo::base\nexport fn Two() int {\n\treturn base::Twice(1);\n}\n";
    let second = library("demo/second", second, &vec![base()], &["demo/base"]);
    let source = "@use demo::middle\n@use demo::second\nfn Main() {}\nexport fn Run() int {\n\treturn middle::Four(10) + second::Two();\n}\n";
    let libs = vec![middle.clone(), second.clone()];
    let app = module(source, None, &libs);
    let app = binary::nxbf::encode_module(&app).unwrap();
    let error = Program::link(&app, &libs).err().unwrap();
    assert!(
        error.contains("differs from") && error.contains("--lib instead"),
        "{error}"
    );
    // Shared as a dynamic library, both use one copy.
    let middle = library("demo/middle", MIDDLE, &vec![base()], &[]);
    let second = library(
        "demo/second",
        "@use demo::base\nexport fn Two() int {\n\treturn base::Twice(1);\n}\n",
        &vec![base()],
        &[],
    );
    let libs = vec![middle, second, base()];
    let dynamic = build(source, None, &libs, &[]);
    assert_eq!(int(&mut vm(&dynamic, &libs), "Run"), 42);
    // Or all of them inside the program.
    let fixed = build(
        source,
        None,
        &libs,
        &["demo/middle", "demo/second", "demo/base"],
    );
    assert_eq!(int(&mut vm(&fixed, &[]), "Run"), 42);
}

#[test]
fn conflicting_copies_are_refused() {
    let middle = library("demo/middle", MIDDLE, &vec![base()], &["demo/base"]);
    let changed = BASE.replace("n * 2", "n * 3");
    let other = vec![library("demo/base", &changed, &vec![], &[])];
    let second = "@use demo::base\nexport fn Two() int {\n\treturn base::Twice(1);\n}\n";
    let second = library("demo/second", second, &other, &["demo/base"]);
    let source =
        "@use demo::middle\nfn Main() {}\nexport fn Run() int {\n\treturn middle::Four(10);\n}\n";
    let app = build(source, None, &vec![middle.clone()], &[]);
    let error = |app: &[u8], libs: &[(String, Vec<u8>)]| Program::link(app, libs).err().unwrap();
    assert!(error(&app, &[middle.clone(), second]).contains("differs from"));
    // A program contains only the functions it needs, so nothing else may use its copy.
    let source = "@use demo::middle\n@use demo::base\nfn Main() {}\nexport fn Run() int {\n\treturn middle::Four(10) + base::Twice(1);\n}\n";
    let external = library("demo/middle", MIDDLE, &vec![base()], &[]);
    let libs = vec![base(), external];
    let refused = static_link::link(&module(source, None, &libs), &libs, &names(&["demo/base"]));
    assert!(refused.unwrap_err().contains("cannot use the statically"));
    // `middle` holds only the parts of `base` it needs, so the copies differ.
    let libs = vec![base(), middle.clone()];
    let refused = static_link::link(&module(source, None, &libs), &libs, &names(&["demo/base"]));
    assert!(refused.unwrap_err().contains("differs from"));
    // With the same copy, the program cannot have its own.
    let inner = nxbf::contained_libraries(&middle.1).unwrap();
    let libs = vec![inner[0].clone(), middle];
    let refused = static_link::link(&module(source, None, &libs), &libs, &names(&["demo/base"]));
    assert!(refused.unwrap_err().contains("also of demo/middle"));
    // The same library both inside and outside.
    let source =
        "@use demo::base\nfn Main() {}\nexport fn Run() int {\n\treturn base::Twice(1);\n}\n";
    let fixed = build(source, None, &vec![base()], &["demo/base"]);
    assert!(error(&fixed, &[base()]).contains("is part of the program"));
}

#[test]
fn a_contained_library_may_use_an_external_one() {
    let libs = vec![base(), library("demo/middle", MIDDLE, &vec![base()], &[])];
    let bytes = build(APP, None, &libs, &["demo/middle"]);
    let missing = Program::link(&bytes, &[]).err().unwrap();
    assert!(missing.contains("missing library: demo/base"));
    assert_eq!(int(&mut vm(&bytes, &[base()]), "Run"), 42);
}

#[test]
fn indirect_uses_are_kept() {
    let library_source = "event Changed(int n);\nstate int seen = 0;\nonevent Changed(int n) {\n\tseen = n;\n}\nexport interface Reader {\n\tRead() int;\n}\nexport struct Meter {\n\tint count;\n}\nexport fn Meter::Read(self) int {\n\treturn self.count;\n}\nexport fn Largest[T any](T a, T b) T {\n\treturn b;\n}\nexport specialize Largest[int];\nexport fn Change(int n) {\n\temit Changed(n);\n}\nexport fn Seen() int {\n\treturn seen;\n}\nexport fn Asked() int {\n\treturn 1;\n}\nexport fn Forgotten() int {\n\treturn 2;\n}\n";
    let libs = vec![library("demo/things", library_source, &vec![], &[])];
    let source = "@use demo::things\nfn Main() {}\nfn read(things::Reader r) int {\n\treturn r.Read();\n}\nexport fn Start() {\n\tthings::Change(5);\n}\nexport fn Run() int {\n\tint sum = read(things::Reader(things::Meter(20))) + things::Seen();\n\tif vm_feature_available(\"demo/things\", \"Asked\") {\n\t\tsum = sum + things::Largest[int](1, 100);\n\t}\n\treturn sum;\n}\n";
    let dynamic = build(source, None, &libs, &[]);
    let fixed = build(source, None, &libs, &["demo/things"]);
    for mut vm in [vm(&dynamic, &libs), vm(&fixed, &[])] {
        vm.invoke("Start", &[]).unwrap();
        while vm.poll().unwrap().is_some() {}
        assert_eq!(int(&mut vm, "Run"), 125);
    }
    assert!(has(&fixed, "demo/things", "Asked"));
    assert!(!has(&fixed, "demo/things", "Forgotten"));
}

#[test]
fn names_known_only_at_run_time_keep_every_library() {
    let libs = vec![base()];
    let source = "@use demo::base\n@use info\nfn Main() {}\nexport fn Run() int {\n\tstring name = \"demo/base\";\n\tif info::FeatureAvailable(name) {\n\t\treturn 1;\n\t}\n\treturn 0;\n}\n";
    let fixed = build(source, None, &libs, &["demo/base"]);
    assert!(has(&fixed, "demo/base", "Unused"));
    assert_eq!(
        int(&mut vm(&fixed, &[]), "Run"),
        int(&mut vm(&build(source, None, &libs, &[]), &libs), "Run")
    );
}

#[test]
fn a_contained_library_needs_its_own_permission() {
    let contract = "#registry\n\tfunction demo::Echo(int) -> int\n\tfunction demo::Other(int) -> int\n#end\n@use demo \"demo\"\n";
    let library_source = format!("{contract}export async fn Echo(int n) int {{\n\treturn await demo::Echo(n);\n}}\nexport async fn Other(int n) int {{\n\treturn await demo::Other(n);\n}}\n");
    let libs = vec![library("demo/bridge", &library_source, &vec![], &[])];
    let source = "@use demo::bridge\nfn Main() {}\nexport async fn Run() int {\n\treturn await bridge::Echo(1);\n}\n";
    let bytes = build(source, None, &libs, &["demo/bridge"]);
    let mut registry = Program::requirements(&bytes, &[]).unwrap();
    // The function only `Other` used is no longer asked for.
    let names: Vec<_> = registry.functions().map(|f| f.name.clone()).collect();
    assert_eq!(names, ["Echo"]);
    let refused = Program::link_with_registry(&bytes, &[], &registry);
    assert!(refused.err().unwrap().contains("not granted"));
    registry.grant_named("demo/bridge=demo::Echo").unwrap();
    Program::link_with_registry(&bytes, &[], &registry).unwrap();
}

#[test]
fn the_dynlibs_switch_blocks_only_external_libraries() {
    let libs = vec![base()];
    let source =
        "@use demo::base\nfn Main() {}\nexport fn Run() int {\n\treturn base::Twice(4);\n}\n";
    let off = ["dynlibs".to_owned()];
    let mut inside = vm(&build(source, None, &libs, &["demo/base"]), &[]);
    inside.disable_features(&off).unwrap();
    assert_eq!(int(&mut inside, "Run"), 8);
    let mut outside = vm(&build(source, None, &libs, &[]), &libs);
    outside.disable_features(&off).unwrap();
    assert!(outside
        .invoke("Run", &[])
        .unwrap_err()
        .contains("feature disabled by VM profile: dynlibs"));
    // What an external library contains comes from outside as well.
    let libs = vec![library("demo/middle", MIDDLE, &libs, &["demo/base"])];
    let mut outside = vm(&build(source, None, &libs, &[]), &libs);
    outside.disable_features(&off).unwrap();
    assert!(outside.invoke("Run", &[]).is_err());
    // The same rule for a program compiled with the restriction.
    let mut m = module(source, None, &vec![base()]);
    m.execution.disabled_features = off.to_vec();
    let bytes = static_link::link(&m, &[base()], &names(&["demo/base"])).unwrap();
    assert_eq!(int(&mut vm(&bytes, &[]), "Run"), 8);
    assert!(static_link::link(&m, &[base()], &names(&[])).is_err());
}

#[test]
fn a_standalone_payload_keeps_contained_libraries_in_the_program() {
    use nexa::standalone;
    let middle = library("demo/middle", MIDDLE, &vec![base()], &["demo/base"]);
    let source =
        "@use demo::middle\nfn Main() {}\nexport fn Run() int {\n\treturn middle::Four(10);\n}\n";
    let libs = vec![middle];
    for (contained, files) in [(vec![], 1), (vec!["demo/middle"], 0)] {
        let app = build(source, None, &libs, &contained);
        let external = if files == 0 { vec![] } else { libs.clone() };
        let payload = standalone::pack(&app, &external).unwrap();
        let (root, included) = standalone::unpack(&payload).unwrap();
        assert_eq!(included.len(), files);
        assert_eq!(int(&mut vm(&root, &included), "Run"), 40);
    }
}

#[test]
fn damaged_library_sections_are_refused() {
    let libs = vec![base(), library("demo/middle", MIDDLE, &vec![base()], &[])];
    let bytes = build(APP, None, &libs, &["demo/base", "demo/middle"]);
    let container = nxbf::decode(&bytes).unwrap();
    let inner = nxbf::contained_libraries(&bytes).unwrap();
    let with = |payload: &[u8]| {
        let sections: Vec<_> = container
            .sections
            .values()
            .map(|s| nxbf::Section {
                payload: if s.name == nxbf::LIBS {
                    payload
                } else {
                    s.payload
                },
                ..*s
            })
            .collect();
        nxbf::encode(container.header, &sections).unwrap()
    };
    let payload = container.sections[nxbf::LIBS].payload;
    assert!(Program::link(&with(payload), &[]).is_ok());
    assert!(binary::decode(&with(&[])).is_err());
    for end in (0..payload.len()).step_by(7) {
        assert!(Program::link(&with(&payload[..end]), &[]).is_err());
    }
    for at in 0..payload.len() {
        let mut damaged = payload.to_vec();
        damaged[at] ^= 0x55;
        // Damage may hit a constant; it must never crash.
        let _ = Program::link(&with(&damaged), &[]);
    }
    // Wrong order, a duplicate, an application and a library with libraries inside.
    let app = module("fn Main() {}\n", None, &vec![]);
    let nested = library("demo/z", MIDDLE, &vec![base()], &["demo/base"]).1;
    for list in [
        vec![inner[1].clone(), inner[0].clone()],
        vec![inner[0].clone(), inner[0].clone()],
        vec![("demo/app".into(), binary::encode(&app).unwrap())],
        vec![("demo/z".into(), nested)],
    ] {
        assert!(nxbf::encode_with_libraries(&app, &list).is_err());
    }
    // A library nobody uses, and one that is missing.
    let unused = nxbf::encode_with_libraries(&app, &inner[..1]).unwrap();
    let error = Program::link(&unused, &[]).err().unwrap();
    assert!(error.contains("not used"), "{error}");
    let root = nxbf::decode_verified(&bytes).unwrap();
    let missing = nxbf::encode_with_libraries(&root, &inner[1..]).unwrap();
    assert!(Program::link(&missing, &[]).is_err());
}

#[test]
fn views_and_generic_types_work_the_same() {
    let registry = contracts::parse(include_str!("fixtures/ui.rows")).unwrap();
    let compile = |source: &str, path: Option<&str>, libs: &Libraries| {
        compiler::compile_named_for_language(
            &[source],
            path.is_some(),
            path,
            libs,
            &registry,
            Language::Sharp,
        )
        .unwrap()
    };
    let models = compile(
        include_str!("fixtures/library-models.nxsh"),
        Some("demo/models"),
        &vec![],
    );
    let mut libs = vec![("demo/models".to_owned(), binary::encode(&models).unwrap())];
    let source = include_str!("fixtures/library-widgets.nxsh");
    let widgets = compile(source, Some("demo/widgets"), &libs);
    libs.push(("demo/widgets".into(), binary::encode(&widgets).unwrap()));
    let app = compile(
        include_str!("fixtures/library-exports-app.nxsh"),
        None,
        &libs,
    );
    let both = names(&["demo/models", "demo/widgets"]);
    let fixed = static_link::link(&app, &libs, &both).unwrap();
    let start = |bytes: &[u8], libs: &[(String, Vec<u8>)]| {
        let host = HostCapabilities {
            ui_enabled: true,
            ..Default::default()
        };
        let program = Program::link_with_registry(bytes, libs, &registry).unwrap();
        let mut vm = Vm::new_with_capabilities(program, Limits::default(), host).unwrap();
        vm.mount().unwrap();
        vm
    };
    let mut inside = start(&fixed, &[]);
    let mut outside = start(&binary::encode(&app).unwrap(), &libs);
    assert_eq!(
        format!("{:?}", inside.take_patches()),
        format!("{:?}", outside.take_patches())
    );
    for name in [
        "CheckExports",
        "CheckTransitively",
        "CheckInterface",
        "CheckConstraint",
    ] {
        assert_eq!(int(&mut inside, name), 42);
        assert_eq!(int(&mut outside, name), 42);
    }
}

#[test]
fn static_library_files_are_only_for_linking() {
    let compiled = module(BASE, Some("demo/base"), &vec![]);
    let archive = static_link::encode_archive(&compiled).unwrap();
    assert_eq!(&archive[..4], static_link::ARCHIVE_MAGIC);
    let (identity, bytes) = static_link::decode_archive(&archive).unwrap();
    assert_eq!(identity, "demo/base");
    assert_eq!(bytes, base().1);
    // The VM loads neither a program nor a library from it.
    assert!(Program::link(&archive, &[]).is_err());
    let app = binary::nxbf::encode_module(&module(
        "@use demo::base\nfn Main() {}\nexport fn Run() int {\n\treturn base::Twice(1);\n}\n",
        None,
        &vec![base()],
    ))
    .unwrap();
    assert!(Program::link(&app, &[("demo/base".into(), archive.clone())]).is_err());
    // Only libraries, only known versions, no libraries inside.
    let program = module("fn Main() {}\n", None, &vec![]);
    assert!(static_link::encode_archive(&program).is_err());
    let mut newer = archive.clone();
    newer[4] = 2;
    assert!(static_link::decode_archive(&newer)
        .unwrap_err()
        .contains("version 2"));
    assert!(static_link::decode_archive(&base().1).is_err());
    let middle = library("demo/middle", MIDDLE, &vec![base()], &["demo/base"]);
    let mut wrapped = static_link::ARCHIVE_MAGIC.to_vec();
    wrapped.push(static_link::ARCHIVE_VERSION);
    wrapped.extend(&middle.1);
    assert!(static_link::decode_archive(&wrapped)
        .unwrap_err()
        .contains("must not contain"));
}
