//! Verified NXBF -> native runtime provisioning -> existing NBP dispatcher.
// VMScript is not part of Beta 2; run with `--features vmscript`.
#![cfg(feature = "vmscript")]
#![cfg(all(
    any(unix, windows),
    not(target_arch = "wasm32"),
    not(feature = "without-int")
))]
use nexa_vm::execution_host::{ExecutionHost, NativeHost};
use nexa_vm::{
    binary,
    bridge::Dispatch,
    contracts::Registry,
    execution::ExecutionDescriptors,
    foreign::{ForeignBinding, ForeignContract, ForeignLanguage},
    linker::Program,
    runtime_host::{link_application, RuntimeHost},
    vm::{Execution, HostRequest, Limits, Vm},
    Function, HostFunction, Id, Language, Module, Op, Signature, Type, Value,
};
use std::{collections::BTreeMap, time::Duration};

fn fixture_module(language: ForeignLanguage, entry: &str, files: &[(&str, &str)]) -> Module {
    let namespace = "nexa_foreign/Calculator";
    let function = Id::symbol(namespace, "Next");
    let signature = Signature {
        args: vec![],
        result: Some(Type::Int),
    };
    let contract = HostFunction {
        id: function,
        alias: namespace.into(),
        name: "Next".into(),
        signature: signature.clone(),
    };
    let binding = ForeignBinding {
        block: Id::symbol("foreign-block", namespace),
        name: "Calculator".into(),
        namespace: namespace.into(),
        language,
        entry: entry.into(),
        files: files
            .iter()
            .map(|(name, source)| ((*name).into(), source.as_bytes().to_vec()))
            .collect::<BTreeMap<_, _>>(),
        functions: vec![ForeignContract {
            id: function,
            name: "Next".into(),
            asynchronous: false,
            signature: signature.clone(),
        }],
        callbacks: vec![],
    };
    Module {
        language: Language::PlusPlus,
        library: false,
        jit: false,
        identity: None,
        library_version: None,
        dependency_versions: Default::default(),
        dependencies: vec![],
        function_exports: vec![],
        type_exports: vec![],
        type_imports: vec![],
        imports: vec![],
        ui: None,
        hosts: vec![contract],
        states: vec![],
        execution: ExecutionDescriptors {
            source_features: Some(0),
            foreign_bindings: vec![binding],
            ..Default::default()
        },
        functions: vec![
            Function {
                id: Id::symbol("fn", "Main"),
                name: "Main".into(),
                exported: true,
                asynchronous: false,
                owner: None,
                signature: Signature {
                    args: vec![],
                    result: None,
                },
                locals: vec![],
                code: vec![Op::Return],
            },
            Function {
                id: Id::symbol("fn", "Run"),
                name: "Run".into(),
                exported: true,
                asynchronous: false,
                owner: None,
                signature,
                locals: vec![],
                code: vec![Op::CallHost(function), Op::Return],
            },
        ],
    }
}
fn fixture(language: ForeignLanguage, entry: &str, files: &[(&str, &str)]) -> Vm {
    let module = fixture_module(language, entry, files);
    let mut registry = Registry::default();
    for contract in &module.hosts {
        registry.register_function(contract.clone()).unwrap();
    }
    let bytes = binary::nxbf::encode_module(&module).unwrap();
    Vm::new(
        Program::link_with_registry(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap()
}
fn request(host: &mut RuntimeHost<'_>) -> HostRequest {
    let Execution::AwaitingHost(request) =
        host.vm_mut().start(Id::symbol("fn", "Run"), &[]).unwrap()
    else {
        panic!("expected host request")
    };
    request
}
fn exercise(mut vm: Vm) {
    let mut host =
        RuntimeHost::new(&mut vm, Duration::from_secs(10), Duration::from_millis(200)).unwrap();
    assert!(host.sessions().is_empty());
    let mut first_session = None;
    for result in [41, 42] {
        let req = request(&mut host);
        let (session, events) = host.begin_foreign(&req, None).unwrap().unwrap();
        assert!(events.is_empty(), "{events:?}");
        if let Some(first) = first_session {
            assert_eq!(first, session);
        } else {
            first_session = Some(session);
        }
        assert_eq!(
            host.receive(session).unwrap(),
            vec![Dispatch::Execution(Execution::Completed(Some(Value::Int(
                result
            ))))]
        );
    }
    let session = first_session.unwrap();
    assert_eq!(host.close_all(), vec![Dispatch::Closed(session)]);
    assert!(host.sessions().is_empty());
}

fn exercise_automatic(module: Module) {
    let bytes = binary::nxbf::encode_module(&module).unwrap();
    // Native opt-in registers the verified foreign contracts; nothing else.
    let program = link_application(&bytes, &[], &Registry::default()).unwrap();
    let mut vm = Vm::new(program, Limits::default()).unwrap();
    let mut host =
        RuntimeHost::new(&mut vm, Duration::from_secs(10), Duration::from_millis(200)).unwrap();
    assert!(host.sessions().is_empty());
    let mut session = None;
    for result in [41, 42] {
        assert!(host
            .start_automatic(Id::symbol("fn", "Run"), &[])
            .unwrap()
            .is_empty());
        let sessions = host.sessions();
        assert_eq!(sessions.len(), 1);
        if let Some(first) = session {
            assert_eq!(first, sessions[0]);
        } else {
            session = Some(sessions[0]);
        }
        assert_eq!(
            host.receive_automatic().unwrap(),
            Some(vec![Dispatch::Execution(Execution::Completed(Some(
                Value::Int(result)
            )))])
        );
        assert_eq!(host.receive_automatic().unwrap(), None); // do not read idle processes
    }
    assert_eq!(host.close_all(), vec![Dispatch::Closed(session.unwrap())]);
    assert!(host.sessions().is_empty());
    // The SDK exposes the same automatic execution path as the CLI, without
    // its providers or binaries. A fresh VM has independent runtime state.
    let mut vm = Vm::new(
        nexa_vm::execution_host::link_application(&bytes, &[], &Registry::default()).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let mut sdk = NativeHost::with_transport_timeouts(
        &mut vm,
        Duration::from_secs(10),
        Duration::from_millis(200),
    )
    .unwrap();
    for result in [41, 42] {
        assert_eq!(sdk.start(Id::symbol("fn", "Run"), &[]).unwrap(), None);
        assert_eq!(
            sdk.poll().unwrap(),
            Some(Execution::Completed(Some(Value::Int(result))))
        );
        assert!(sdk.take_progress());
        assert_eq!(sdk.poll().unwrap(), None);
        assert!(sdk.vm().pending_requests().is_empty());
    }
}

#[test]
fn ordinary_host_requests_are_not_claimed_by_automatic_forwarding() {
    let mut module = fixture_module(
        ForeignLanguage::Python,
        "Calculator.py",
        &[("Calculator.py", "def Next(): return 42\n")],
    );
    module.execution.foreign_bindings.clear();
    let mut registry = Registry::default();
    registry.register_function(module.hosts[0].clone()).unwrap();
    let bytes = binary::nxbf::encode_module(&module).unwrap();
    // Native opt-in must not create ordinary host grants from NXBF metadata.
    assert!(link_application(&bytes, &[], &Registry::default()).is_err());
    let mut vm = Vm::new(
        link_application(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let mut host =
        RuntimeHost::new(&mut vm, Duration::from_secs(1), Duration::from_millis(200)).unwrap();
    let events = host.start_automatic(Id::symbol("fn", "Run"), &[]).unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(request))] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert!(host.sessions().is_empty());
    assert_eq!(host.receive_automatic().unwrap(), None);
    assert_eq!(
        host.resume_host_automatic(request.sequence, Some(Value::Int(7)))
            .unwrap(),
        vec![Dispatch::Execution(Execution::Completed(Some(Value::Int(
            7
        ))))]
    );
    drop(host);
    let mut sdk = NativeHost::new(&mut vm).unwrap();
    let Some(Execution::AwaitingHost(request)) = sdk.start(Id::symbol("fn", "Run"), &[]).unwrap()
    else {
        panic!("expected ordinary host request")
    };
    assert!(sdk.can_resume_provider(request.sequence));
    assert_eq!(
        sdk.resume(request.sequence, Some(Value::Int(9))).unwrap(),
        Some(Execution::Completed(Some(Value::Int(9))))
    );
}

#[test]
fn native_sdk_link_requires_each_language_build_feature() {
    for (language, entry, name, enabled) in [
        (
            ForeignLanguage::Python,
            "Calculator.py",
            "Calculator.py",
            cfg!(feature = "scriptrun-python"),
        ),
        (
            ForeignLanguage::NodeJs,
            "Calculator.cjs",
            "Calculator.cjs",
            cfg!(feature = "scriptrun-nodejs"),
        ),
        (
            ForeignLanguage::Php,
            "Calculator.php",
            "Calculator.php",
            cfg!(feature = "scriptrun-php"),
        ),
        (
            ForeignLanguage::Java,
            "pkg.Calculator",
            "pkg/Calculator.java",
            cfg!(feature = "vmrun-java"),
        ),
    ] {
        // Linking verifies metadata but never starts or parses external runtime code.
        let module = fixture_module(language, entry, &[(name, "")]);
        let bytes = binary::nxbf::encode_module(&module).unwrap();
        assert_eq!(
            nexa_vm::execution_host::link_application(&bytes, &[], &Registry::default()).is_ok(),
            enabled,
            "{language:?}"
        );
    }
}

#[test]
fn native_sdk_rejects_nxbf_without_foreign_files() {
    let module = fixture_module(
        ForeignLanguage::Python,
        "Calculator.py",
        &[("Calculator.py", "def Next(): return 42\n")],
    );
    let bytes = binary::nxbf::encode_module(&module).unwrap();
    let container = binary::nxbf::decode(&bytes).unwrap();
    assert!(container.sections.contains_key(binary::nxbf::FILES));
    let sections: Vec<_> = container
        .sections
        .values()
        .copied()
        .filter(|section| section.name != binary::nxbf::FILES)
        .collect();
    let invalid = binary::nxbf::encode(container.header, &sections).unwrap();
    let error = nexa_vm::execution_host::link_application(&invalid, &[], &Registry::default())
        .err()
        .unwrap();
    assert!(error.contains(".files"), "{error}");
}

#[test]
#[cfg(not(feature = "scriptrun-python"))]
fn disabled_language_is_rejected_by_native_link_and_automatic_dispatch() {
    let module = fixture_module(
        ForeignLanguage::Python,
        "Calculator.py",
        &[("Calculator.py", "def Next(): return 42\n")],
    );
    let bytes = binary::nxbf::encode_module(&module).unwrap();
    assert!(link_application(&bytes, &[], &Registry::default()).is_err());
    let mut vm = fixture(
        ForeignLanguage::Python,
        "Calculator.py",
        &[("Calculator.py", "def Next(): return 42\n")],
    );
    let mut host =
        RuntimeHost::new(&mut vm, Duration::from_secs(1), Duration::from_millis(200)).unwrap();
    let events = host.start_automatic(Id::symbol("fn", "Run"), &[]).unwrap();
    assert!(events.iter().any(|e| matches!(e, Dispatch::Failed(_, error) if error == "foreign runtime not enabled in this native build")), "{events:?}");
    assert!(host.sessions().is_empty());
    assert!(host.vm().pending_requests().is_empty());
}

#[test]
#[cfg(not(feature = "scriptrun-python"))]
fn disabled_language_does_not_launch() {
    let mut vm = fixture(
        ForeignLanguage::Python,
        "Calculator.py",
        &[("Calculator.py", "def Next(): return 42\n")],
    );
    let mut host =
        RuntimeHost::new(&mut vm, Duration::from_secs(1), Duration::from_millis(200)).unwrap();
    let req = request(&mut host);
    assert_eq!(
        host.begin_foreign(&req, None).unwrap_err(),
        "foreign runtime not enabled in this native build"
    );
    assert!(host.sessions().is_empty());
}

#[test]
#[cfg(feature = "scriptrun-python")]
#[ignore = "requires Python"]
fn python_from_nxbf() {
    exercise(fixture(ForeignLanguage::Python, "Calculator.py", &[
        ("Calculator.py", "from helper import step\ncount = 40\ndef Next():\n global count\n count = step(count)\n return count\n"),
        ("helper.py", "def step(v): return v + 1\n"),
    ]));
}
#[test]
#[cfg(feature = "scriptrun-nodejs")]
#[ignore = "requires Node.js"]
fn node_from_nxbf() {
    exercise(fixture(
        ForeignLanguage::NodeJs,
        "__nexa_binding.cjs",
        &[
            (
                "__nexa_binding.cjs",
                "module.exports = require('./Calculator.cjs');\n",
            ),
            (
                "Calculator.cjs",
                "let count = 40n; exports.Next = () => ++count;\n",
            ),
        ],
    ));
}
#[test]
#[cfg(feature = "scriptrun-php")]
#[ignore = "requires PHP"]
fn php_from_nxbf() {
    exercise(fixture(
        ForeignLanguage::Php,
        "__nexa_binding.php",
        &[
            (
                "__nexa_binding.php",
                "<?php return require __DIR__ . '/Calculator.php';\n",
            ),
            (
                "Calculator.php",
                "<?php return ['Next' => function() { static $count = 40; return ++$count; }];\n",
            ),
        ],
    ));
}
#[test]
#[cfg(feature = "vmrun-java")]
#[ignore = "requires JDK 17+"]
fn java_from_nxbf() {
    exercise(fixture(ForeignLanguage::Java, "pkg.Calculator", &[
        ("pkg/Calculator.java", "package pkg; public class Calculator { private static long count = 40; public static long Next() { return Helper.step(++count); } }"),
        ("pkg/Helper.java", "package pkg; public class Helper { public static long step(long n) { return n; } }"),
    ]));
}

#[test]
#[cfg(feature = "scriptrun-python")]
#[ignore = "requires Python"]
fn python_automatic_from_nxbf() {
    exercise_automatic(fixture_module(ForeignLanguage::Python, "Calculator.py", &[
        ("Calculator.py", "from helper import step\ncount = 40\ndef Next():\n global count\n count = step(count)\n return count\n"),
        ("helper.py", "def step(v): return v + 1\n"),
    ]));
}

// Resources and foreign files share one table, even when their logical
// names match. Only the foreign block may materialize its own file.
#[test]
#[cfg(not(any(feature = "without-resources", feature = "without-string")))]
fn shared_files_preserve_resource_and_foreign_contexts() {
    let mut module = fixture_module(
        ForeignLanguage::Python,
        "Calculator.py",
        &[
            ("Calculator.py", "def Next(): return 42\n"),
            ("TEXT", "foreign data"),
        ],
    );
    module.execution.source_features = Some(nexa_vm::features::SOURCE_RESOURCES);
    module
        .execution
        .embedded_resources
        .push(nexa_vm::execution::EmbeddedResource {
            name: "TEXT".into(),
            data: b"resource data".to_vec(),
            text: true,
        });
    let resource = Value::text("resource data").unwrap();
    module.states.push(nexa_vm::State {
        name: "Saved".into(),
        storage: nexa_vm::Storage::State,
        initial: resource.clone(),
    });
    module.functions.push(Function {
        id: Id::symbol("fn", "Read"),
        name: "Read".into(),
        exported: true,
        asynchronous: false,
        owner: None,
        signature: Signature {
            args: vec![],
            result: Some(Type::String),
        },
        locals: vec![],
        code: vec![
            Op::Const(resource.clone()),
            Op::Pop,
            Op::LoadState(0),
            Op::Return,
        ],
    });
    let bytes = binary::encode(&module).unwrap();
    let container = binary::nxbf::decode(&bytes).unwrap();
    let sections: Vec<_> = container.sections.values().rev().copied().collect();
    let reordered = binary::nxbf::encode(container.header, &sections).unwrap();
    let decoded = binary::decode(&reordered).unwrap();
    assert_eq!(
        decoded.execution.embedded_resources,
        module.execution.embedded_resources
    );
    assert!(decoded.execution.filesystem_resources.is_empty());
    assert_eq!(
        decoded.execution.foreign_bindings,
        module.execution.foreign_bindings
    );
    assert_eq!(decoded.states, module.states);
    assert_eq!(decoded.functions, module.functions);
    let without_files: Vec<_> = sections
        .iter()
        .copied()
        .filter(|s| s.name != binary::nxbf::FILES)
        .collect();
    assert!(
        binary::decode(&binary::nxbf::encode(container.header, &without_files).unwrap()).is_err()
    );
}

#[test]
#[cfg(feature = "scriptrun-nodejs")]
#[ignore = "requires Node.js"]
fn node_automatic_from_nxbf() {
    exercise_automatic(fixture_module(
        ForeignLanguage::NodeJs,
        "__nexa_binding.cjs",
        &[
            (
                "__nexa_binding.cjs",
                "module.exports = require('./Calculator.cjs');\n",
            ),
            (
                "Calculator.cjs",
                "let count = 40n; exports.Next = () => ++count;\n",
            ),
        ],
    ));
}

#[test]
#[cfg(feature = "scriptrun-php")]
#[ignore = "requires PHP"]
fn php_automatic_from_nxbf() {
    exercise_automatic(fixture_module(
        ForeignLanguage::Php,
        "__nexa_binding.php",
        &[
            (
                "__nexa_binding.php",
                "<?php return require __DIR__ . '/Calculator.php';\n",
            ),
            (
                "Calculator.php",
                "<?php return ['Next' => function() { static $count = 40; return ++$count; }];\n",
            ),
        ],
    ));
}

#[test]
#[cfg(feature = "vmrun-java")]
#[ignore = "requires JDK 17+"]
fn java_automatic_from_nxbf() {
    exercise_automatic(fixture_module(ForeignLanguage::Java, "pkg.Calculator", &[
        ("pkg/Calculator.java", "package pkg; public class Calculator { private static long count = 40; public static long Next() { return Helper.step(++count); } }"),
        ("pkg/Helper.java", "package pkg; public class Helper { public static long step(long n) { return n; } }"),
    ]));
}

#[cfg(all(
    feature = "scriptrun-python",
    not(any(feature = "without-async", feature = "without-await"))
))]
fn async_callback_module(nested: bool) -> (Module, Registry, Id) {
    let source = if nested {
        "async def Next(): return (await nexa.Callback()) + 1\nasync def Inner(): return 41\n"
    } else {
        "async def Next(): return (await nexa.Callback()) + 1\n"
    };
    let mut module = fixture_module(
        ForeignLanguage::Python,
        "Calculator.py",
        &[("Calculator.py", source)],
    );
    let signature = module.hosts[0].signature.clone();
    let parent = module.hosts[0].id;
    let alias = if nested {
        "nexa_foreign/Calculator"
    } else {
        "demo"
    };
    let child = HostFunction {
        id: Id::symbol(alias, "Inner"),
        alias: alias.into(),
        name: "Inner".into(),
        signature: signature.clone(),
    };
    let mut registry = Registry::default();
    if !nested {
        registry.register_function(child.clone()).unwrap();
    }
    let binding = &mut module.execution.foreign_bindings[0];
    binding.functions[0].asynchronous = true;
    if nested {
        binding.functions.push(ForeignContract {
            id: child.id,
            name: child.name.clone(),
            asynchronous: true,
            signature: signature.clone(),
        });
    }
    let callback = Id::symbol("fn", "Callback");
    binding.callbacks.push(ForeignContract {
        id: callback,
        name: "Callback".into(),
        asynchronous: true,
        signature: signature.clone(),
    });
    module.functions[1].asynchronous = true;
    module.functions[1].code = vec![Op::AwaitHost(parent), Op::Return];
    module.functions.push(Function {
        id: callback,
        name: "Callback".into(),
        exported: false,
        asynchronous: true,
        owner: None,
        signature,
        locals: vec![],
        code: vec![Op::AwaitHost(child.id), Op::Return],
    });
    let child_id = child.id;
    module.hosts.push(child);
    (module, registry, child_id)
}

#[test]
#[cfg(all(
    feature = "scriptrun-python",
    not(any(feature = "without-async", feature = "without-await"))
))]
#[ignore = "requires Python"]
fn automatic_nested_foreign_call_keeps_callback_context() {
    let (module, registry, _) = async_callback_module(true);
    let bytes = binary::nxbf::encode_module(&module).unwrap();
    let mut vm = Vm::new(
        link_application(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let mut host =
        RuntimeHost::new(&mut vm, Duration::from_secs(10), Duration::from_millis(200)).unwrap();
    assert!(host
        .start_automatic(Id::symbol("fn", "Run"), &[])
        .unwrap()
        .is_empty());
    assert_eq!(host.receive_automatic().unwrap(), Some(vec![])); // callback sends nested CALL
    assert_eq!(host.sessions().len(), 1);
    assert_eq!(host.receive_automatic().unwrap(), Some(vec![])); // nested return sends CALLBACK_RETURN
    assert_eq!(
        host.receive_automatic().unwrap(),
        Some(vec![Dispatch::Execution(Execution::Completed(Some(
            Value::Int(42)
        )))])
    );
    assert_eq!(host.receive_automatic().unwrap(), None);
    assert!(host.vm().pending_requests().is_empty());
}

#[test]
#[cfg(all(
    feature = "scriptrun-python",
    not(any(feature = "without-async", feature = "without-await"))
))]
#[ignore = "requires Python"]
fn automatic_callback_waits_for_ordinary_provider() {
    let (module, registry, child) = async_callback_module(false);
    let bytes = binary::nxbf::encode_module(&module).unwrap();
    let mut vm = Vm::new(
        link_application(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let mut host =
        RuntimeHost::new(&mut vm, Duration::from_secs(10), Duration::from_millis(200)).unwrap();
    assert!(host
        .start_automatic(Id::symbol("fn", "Run"), &[])
        .unwrap()
        .is_empty());
    let events = host.receive_automatic().unwrap().unwrap();
    let [Dispatch::Execution(Execution::AwaitingHost(request))] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert_eq!(request.function, child);
    assert_eq!(host.receive_automatic().unwrap(), None); // do not wait on a callback's parent
    assert!(host
        .resume_host_automatic(request.sequence, Some(Value::Int(41)))
        .unwrap()
        .is_empty());
    assert_eq!(
        host.receive_automatic().unwrap(),
        Some(vec![Dispatch::Execution(Execution::Completed(Some(
            Value::Int(42)
        )))])
    );
    assert!(host.vm().pending_requests().is_empty());
}

#[test]
#[cfg(all(
    feature = "scriptrun-python",
    not(any(feature = "without-async", feature = "without-await"))
))]
#[ignore = "requires Python"]
fn native_sdk_resumes_foreign_callback_through_ordinary_provider() {
    let (module, registry, child) = async_callback_module(false);
    let bytes = binary::nxbf::encode_module(&module).unwrap();
    let mut vm = Vm::new(
        nexa_vm::execution_host::link_application(&bytes, &[], &registry).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let mut sdk = NativeHost::new(&mut vm).unwrap();
    assert_eq!(sdk.start(Id::symbol("fn", "Run"), &[]).unwrap(), None);
    let Some(Execution::AwaitingHost(request)) = sdk.poll().unwrap() else {
        panic!("expected ordinary callback provider request")
    };
    assert_eq!(request.function, child);
    assert!(sdk.can_resume_provider(request.sequence));
    assert_eq!(
        sdk.resume(request.sequence, Some(Value::Int(41))).unwrap(),
        None
    );
    assert_eq!(
        sdk.poll().unwrap(),
        Some(Execution::Completed(Some(Value::Int(42))))
    );
    assert!(sdk.vm().pending_requests().is_empty());
}

#[cfg(all(
    feature = "runtime-cli",
    not(feature = "payload-cli"),
    feature = "scriptrun-python",
    not(any(
        feature = "without-string",
        feature = "without-async",
        feature = "without-await"
    ))
))]
#[test]
#[ignore = "requires Python and the native CLI"]
fn native_run_routes_foreign_callback_and_continues_entry() {
    // Use the ordinary executable, not a RuntimeHost-specific test driver.
    let (mut module, _, child) = async_callback_module(false);
    let print = Id::new(nexa_vm::text_host::PRINT_LINE).unwrap();
    let registry = nexa_vm::contracts::parse(nexa_vm::text_host::CONTRACT).unwrap();
    module.hosts.retain(|host| host.id != child);
    module.hosts.push(registry.function(print).unwrap().clone());
    let callback = module
        .functions
        .iter_mut()
        .find(|f| f.name == "Callback")
        .unwrap();
    callback.code = vec![
        Op::Const(Value::text("callback").unwrap()),
        Op::AwaitHost(print),
        Op::Const(Value::Int(41)),
        Op::Return,
    ];
    let run = module
        .functions
        .iter_mut()
        .find(|f| f.name == "Run")
        .unwrap();
    let parent = module.execution.foreign_bindings[0].functions[0].id;
    run.signature.result = None;
    run.code = vec![
        Op::AwaitHost(parent),
        Op::Pop,
        Op::Const(Value::text("entry").unwrap()),
        Op::AwaitHost(print),
        Op::Return,
    ];
    let bytes = binary::nxbf::encode_module(&module).unwrap();

    let directory = std::env::temp_dir().join(format!(
        "nexa-cli-foreign-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&directory).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(directory.clone());
    let path = directory.join("app.nxb");
    std::fs::write(&path, bytes).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_nxvm"))
        .arg("run")
        .arg(&path)
        .args(["--entry", "Run"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .replace("\r\n", "\n"),
        "callback\nentry\n"
    );
}

#[cfg(not(feature = "without-dynlibs"))]
fn foreign_library(path: &str, value: i64) -> Module {
    let mut lib = fixture_module(
        ForeignLanguage::Python,
        "Calculator.py",
        &[("Calculator.py", "def Next(): return nexa.Callback()\n")],
    );
    lib.library = true;
    lib.identity = Some(path.into());
    lib.library_version = Some(nexa_vm::LibraryVersion::INITIAL);
    let namespace = nexa_vm::foreign::namespace(Some(path), "Calculator");
    let binding = &mut lib.execution.foreign_bindings[0];
    binding.namespace = namespace.clone();
    binding.block = Id::symbol("foreign-block", &namespace);
    let id = Id::symbol(&namespace, "Next");
    binding.functions[0].id = id;
    lib.hosts[0].id = id;
    lib.hosts[0].alias = namespace;
    let signature = lib.hosts[0].signature.clone();
    let callback = Id::symbol("function", "Callback");
    binding.callbacks.push(ForeignContract {
        id: callback,
        name: "Callback".into(),
        asynchronous: false,
        signature: signature.clone(),
    });
    lib.functions.remove(0);
    lib.functions[0].id = Id::symbol("function", "Run");
    lib.functions[0].code = vec![Op::CallHost(id), Op::Return];
    lib.functions.push(Function {
        id: callback,
        name: "Callback".into(),
        exported: false,
        asynchronous: false,
        owner: None,
        signature,
        locals: vec![],
        code: vec![Op::Const(Value::Int(value)), Op::Return],
    });
    lib.function_exports = vec![nexa_vm::FunctionExport::initial(&lib.functions[0])];
    lib
}

#[cfg(not(feature = "without-dynlibs"))]
fn dynlib_import(module: &mut Module, path: &str, name: &str) -> Id {
    let id = Id::symbol(path, name);
    module.dependencies.push(path.into());
    module
        .dependency_versions
        .insert(path.into(), nexa_vm::LibraryVersion::INITIAL);
    module.imports.push(nexa_vm::Import {
        id,
        target: Id::symbol("function", name),
        asynchronous: false,
        alias: path.into(),
        symbol: name.into(),
        symbol_version: Some(nexa_vm::SymbolVersion::INITIAL),
        signature: Signature {
            args: vec![],
            result: Some(Type::Int),
        },
    });
    id
}

#[cfg(not(feature = "without-dynlibs"))]
fn dynlib_graph() -> (Module, Vec<(String, Vec<u8>)>) {
    let first = foreign_library("demo/first", 41);
    let second = foreign_library("demo/second", 42);
    // The second library is reachable only transitively.
    let mut middle = foreign_library("demo/middle", 0);
    middle.execution.foreign_bindings.clear();
    middle.hosts.clear();
    middle.functions.truncate(1);
    let imported = dynlib_import(&mut middle, "demo/second", "Run");
    middle.functions[0].code = vec![Op::CallImport(imported), Op::Return];
    let mut app = fixture_module(
        ForeignLanguage::Python,
        "Calculator.py",
        &[("Calculator.py", "")],
    );
    app.execution.foreign_bindings.clear();
    app.hosts.clear();
    let imported = dynlib_import(&mut app, "demo/first", "Run");
    app.functions[1].code = vec![Op::CallImport(imported), Op::Return];
    let imported = dynlib_import(&mut app, "demo/middle", "Run");
    let mut other = app.functions[1].clone();
    other.id = Id::symbol("fn", "Other");
    other.name = "Other".into();
    other.code = vec![Op::CallImport(imported), Op::Return];
    app.functions.push(other);
    let libs = [first, second, middle]
        .into_iter()
        .map(|m| {
            (
                m.identity.clone().unwrap(),
                binary::nxbf::encode_module(&m).unwrap(),
            )
        })
        .collect();
    (app, libs)
}

#[test]
#[cfg(not(feature = "without-dynlibs"))]
fn dynlib_native_link_enforces_features_and_module_ownership() {
    let (mut app, libs) = dynlib_graph();
    let bytes = binary::nxbf::encode_module(&app).unwrap();
    let registry = Registry::default();
    assert!(Program::link_with_registry(&bytes, &libs, &registry).is_err());
    let result = link_application(&bytes, &libs, &registry);
    assert_eq!(result.is_ok(), cfg!(feature = "scriptrun-python"));
    if let Ok(p) = result {
        assert!(p.has_foreign_bindings());
    }
    // A verified foreign contract may not be claimed by an importing module.
    let foreign = binary::decode(&libs[0].1).unwrap().hosts[0].clone();
    app.hosts.push(foreign.clone());
    app.functions[1].code = vec![Op::CallHost(foreign.id), Op::Return];
    let bytes = binary::nxbf::encode_module(&app).unwrap();
    let err = link_application(&bytes, &libs, &registry).err().unwrap();
    assert!(err.contains("belongs to another module"), "{err}");
    // A supplied but unreachable foreign library does not activate a runtime.
    app.dependencies.clear();
    app.dependency_versions.clear();
    app.imports.clear();
    app.hosts.clear();
    app.functions.truncate(1);
    let p = link_application(
        &binary::nxbf::encode_module(&app).unwrap(),
        &libs,
        &registry,
    )
    .unwrap();
    assert!(!p.has_foreign_bindings());
}

#[test]
#[cfg(all(feature = "scriptrun-python", not(feature = "without-dynlibs")))]
fn dynlib_foreign_opt_in_does_not_grant_ordinary_hosts() {
    let (app, mut libs) = dynlib_graph();
    let mut lib = binary::decode(&libs[0].1).unwrap();
    let ordinary = HostFunction {
        id: nexa_vm::contracts::function_id("demo", "Ordinary"),
        alias: "demo".into(),
        name: "Ordinary".into(),
        signature: Signature {
            args: vec![],
            result: Some(Type::Int),
        },
    };
    lib.hosts.push(ordinary.clone());
    lib.functions.last_mut().unwrap().code = vec![Op::CallHost(ordinary.id), Op::Return];
    libs[0].1 = binary::nxbf::encode_module(&lib).unwrap();
    let bytes = binary::nxbf::encode_module(&app).unwrap();
    let mut registry = Registry::default();
    registry.register_function(ordinary.clone()).unwrap();
    assert!(link_application(&bytes, &libs, &registry).is_err());
    registry
        .grant_library_host("demo/first", ordinary.id)
        .unwrap();
    assert!(link_application(&bytes, &libs, &registry).is_ok());
}

#[test]
#[cfg(all(feature = "scriptrun-python", not(feature = "without-dynlibs")))]
#[ignore = "requires Python"]
fn dynlib_runtime_isolation_and_callback_origin() {
    let (app, libs) = dynlib_graph();
    let p = link_application(
        &binary::nxbf::encode_module(&app).unwrap(),
        &libs,
        &Registry::default(),
    )
    .unwrap();
    let mut vm = Vm::new(p, Limits::default()).unwrap();
    let mut host =
        RuntimeHost::new(&mut vm, Duration::from_secs(10), Duration::from_millis(200)).unwrap();
    for (name, value, count) in [("Run", 41, 1), ("Other", 42, 2), ("Run", 41, 2)] {
        assert!(host
            .start_automatic(Id::symbol("fn", name), &[])
            .unwrap()
            .is_empty());
        assert_eq!(host.sessions().len(), count);
        assert_eq!(host.receive_automatic().unwrap(), Some(vec![])); // callback in defining module
        assert_eq!(
            host.receive_automatic().unwrap(),
            Some(vec![Dispatch::Execution(Execution::Completed(Some(
                Value::Int(value)
            )))])
        );
        assert!(host.vm().pending_requests().is_empty());
    }
}
