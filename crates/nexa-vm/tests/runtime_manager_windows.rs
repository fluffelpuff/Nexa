//! Opt-in integration tests for the standalone Windows process manager. The four
//! installed language runtimes (and javac for the Java fixture) are required.
// VMScript is not part of Beta 1; run with `--features vmscript`.
#![cfg(feature = "vmscript")]
#![cfg(windows)]
#[path = "../src/runtime_manager_windows.rs"]
mod runtime_manager;
use nexa::{
    bridge::{Configuration, Contract, Frame, Message},
    Id, Signature, Type, Value,
};
use runtime_manager::{resolve_runtime, Entry, Language, RuntimeKey, RuntimeManager, RuntimeSpec};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

static NEXT: AtomicU64 = AtomicU64::new(1);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "nexa-runtime-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self, name: &str, source: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, source).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn adapter(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../src/bridge/adapters")
        .join(name)
}
fn key(stack: u64) -> RuntimeKey {
    RuntimeKey {
        stack,
        block: Id::new(1).unwrap(),
    }
}
fn manager() -> RuntimeManager {
    RuntimeManager::new(Duration::from_secs(5), Duration::from_millis(200)).unwrap()
}
fn initialize(manager: &mut RuntimeManager, session: u64) {
    let hello = Frame {
        id: 0,
        message: Message::Hello,
    };
    manager.send(session, &hello).unwrap();
    assert_eq!(manager.receive(session).unwrap(), hello);
    let config = Configuration {
        functions: vec![Contract {
            id: Id::new(1).unwrap(),
            name: "Next".into(),
            asynchronous: false,
            signature: Signature {
                args: vec![],
                result: Some(Type::Int),
            },
        }],
        callbacks: vec![],
    };
    manager
        .send(
            session,
            &Frame {
                id: 0,
                message: Message::Config(config),
            },
        )
        .unwrap();
}
fn next(manager: &mut RuntimeManager, session: u64, call_id: usize, expected: i64) {
    manager
        .send(
            session,
            &Frame {
                id: call_id,
                message: Message::Call {
                    function: Id::new(1).unwrap(),
                    args: vec![],
                },
            },
        )
        .unwrap();
    assert_eq!(
        manager.receive(session).unwrap(),
        Frame {
            id: call_id,
            message: Message::Return(Some(Value::Int(expected)))
        }
    );
}
fn close(manager: &mut RuntimeManager, session: u64) {
    manager
        .send(
            session,
            &Frame {
                id: 0,
                message: Message::Close,
            },
        )
        .unwrap();
    manager.stop(session).unwrap();
}
fn stateful(entry: Entry) {
    let spec = RuntimeSpec {
        executable: None,
        entry,
    };
    let mut manager = manager();
    assert!(manager.sessions().is_empty());
    let (a, fresh) = manager.get_or_start(key(1), &spec).unwrap();
    assert!(fresh);
    initialize(&mut manager, a);
    next(&mut manager, a, 1, 1);
    assert_eq!(manager.get_or_start(key(1), &spec).unwrap(), (a, false));
    next(&mut manager, a, 3, 2);
    let (b, fresh) = manager.get_or_start(key(2), &spec).unwrap();
    assert!(fresh);
    assert_ne!(a, b);
    initialize(&mut manager, b);
    next(&mut manager, b, 1, 1);
    assert_eq!(manager.stack_sessions(1), vec![a]);
    close(&mut manager, a);
    assert_eq!(manager.session(key(1)), None);
    next(&mut manager, b, 3, 2);
    close(&mut manager, b);
    assert!(manager.sessions().is_empty());
}
#[test]
fn invalid_paths_are_rejected() {
    assert!(resolve_runtime(Language::Python, Some(Path::new("python3"))).is_err());
    let fixture = Fixture::new();
    assert!(resolve_runtime(
        Language::Python,
        Some(&fixture.file("not-executable.cmd", "x"))
    )
    .is_err());
    assert!(resolve_runtime(Language::Python, Some(&fixture.0.join("missing.exe"))).is_err());
    assert!(RuntimeManager::new(Duration::ZERO, Duration::ZERO).is_err());
}
#[test]
#[ignore = "requires Python"]
fn python_lifetime() {
    let fixture = Fixture::new();
    stateful(Entry::Python {
        adapter: adapter("python.py"),
        module: fixture.file(
            "foreign.py",
            "count = 0\ndef Next():\n global count\n count += 1\n return count\n",
        ),
    });
}
#[test]
#[ignore = "requires Node.js"]
fn node_lifetime() {
    let fixture = Fixture::new();
    stateful(Entry::NodeJs {
        adapter: adapter("nodejs.cjs"),
        module: fixture.file(
            "foreign.cjs",
            "let count=0n; module.exports={Next:()=>++count};",
        ),
    });
}
#[test]
#[ignore = "requires PHP"]
fn php_lifetime() {
    let fixture = Fixture::new();
    stateful(Entry::Php {
        adapter: adapter("php.php"),
        module: fixture.file(
            "foreign.php",
            "<?php return ['Next'=>function(){static $count=0; return ++$count;}];",
        ),
    });
}
#[test]
#[ignore = "requires Java 17+ and javac"]
fn java_lifetime() {
    let fixture = Fixture::new();
    let source = fixture.file(
        "Counter.java",
        "public class Counter { static long count; public static long Next(){return ++count;} }",
    );
    assert!(Command::new("javac")
        .args(["--release", "17", "-d"])
        .arg(&fixture.0)
        .arg(adapter("NexaBridge.java"))
        .arg(source)
        .status()
        .unwrap()
        .success());
    stateful(Entry::Java {
        classes: fixture.0.clone(),
        export_class: "Counter".into(),
    });
}
#[test]
#[ignore = "requires Python"]
fn failed_transport_is_not_reused() {
    let fixture = Fixture::new();
    let spec = RuntimeSpec {
        executable: None,
        entry: Entry::Python {
            adapter: adapter("python.py"),
            module: fixture.file("foreign.py", "import os\ndef Next(): os._exit(7)\n"),
        },
    };
    let mut manager = manager();
    let (session, _) = manager.get_or_start(key(1), &spec).unwrap();
    initialize(&mut manager, session);
    manager
        .send(
            session,
            &Frame {
                id: 1,
                message: Message::Call {
                    function: Id::new(1).unwrap(),
                    args: vec![],
                },
            },
        )
        .unwrap();
    assert!(manager.receive(session).is_err());
    assert!(manager.get_or_start(key(1), &spec).is_err());
    manager.stop(session).unwrap();
    assert!(manager.sessions().is_empty());
}

#[test]
#[ignore = "requires Python"]
fn blocked_read_fails_closed() {
    let fixture = Fixture::new();
    let spec = RuntimeSpec {
        executable: None,
        entry: Entry::Python {
            adapter: adapter("python.py"),
            module: fixture.file(
                "foreign.py",
                "import time\ndef Next(): time.sleep(60); return 1\n",
            ),
        },
    };
    let mut manager =
        RuntimeManager::new(Duration::from_secs(3), Duration::from_millis(200)).unwrap();
    let (session, _) = manager.get_or_start(key(1), &spec).unwrap();
    initialize(&mut manager, session);
    manager
        .send(
            session,
            &Frame {
                id: 1,
                message: Message::Call {
                    function: Id::new(1).unwrap(),
                    args: vec![],
                },
            },
        )
        .unwrap();
    let start = std::time::Instant::now();
    assert!(manager.receive(session).is_err());
    assert!(start.elapsed() < Duration::from_secs(10));
    assert!(manager.get_or_start(key(1), &spec).is_err());
    manager.stop(session).unwrap();
    assert!(manager.sessions().is_empty());
}
