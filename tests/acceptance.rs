//! Acceptance checks for bounded fault reporting and malformed bytecode.

use nexa::{
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

/// Builds the deliberately faulting application and its minimal component registry. Returns
/// `(Module, contracts::Registry)`; panics if fixture compilation or registry parsing fails.
fn example() -> (Module, contracts::Registry) {
    let r = contracts::parse("component - testRoot").unwrap();
    let m = compiler::compile_with_registry(&["export fn Evaluate() int {\n\treturn Crash(0);\n}\nfn Crash(int n) int {\n\treturn 42 / n;\n}\ncomponent Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n"], false, &[], &r).unwrap();
    (m, r)
}

/// Checks that a division fault reports an NXBC trace containing both the exported entry point and
/// the failing callee.
#[test]
fn bounded_fault_trace() {
    let (m, r) = example();
    let mut v = Vm::new(
        linker::Program::link_with_registry(&binary::encode(&m).unwrap(), &[], &r).unwrap(),
        Limits::default(),
    )
    .unwrap();
    let e = v.invoke("Evaluate", &[]).unwrap_err();
    assert!(e.contains("NXBC trace"));
    assert!(e.contains("Crash") && e.contains("Evaluate"));
}

/// Rejects every truncated prefix and checks that any deterministically mutated binary accepted by
/// the decoder also verifies and round-trips.
#[test]
fn malformed_binary_corpus() {
    let (m, _) = example();
    let b = binary::encode(&m).unwrap();
    // Every proper prefix is incomplete and must be rejected before verification.
    for i in 0..b.len() {
        assert!(binary::decode(&b[..i]).is_err(), "accepted truncation {i}");
    }
    let mut x = 0x9e3779b9u32;
    for _ in 0..1024 {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut bad = b.clone();
        let i = (x as usize) % bad.len();
        bad[i] ^= ((x >> 16) as u8) | 1;
        // A mutated binary may still be valid; acceptance must imply verifier and round-trip consistency.
        if let Ok(decoded) = binary::decode(&bad) {
            verifier::verify(&decoded).unwrap();
            assert_eq!(
                binary::decode(&binary::encode(&decoded).unwrap()).unwrap(),
                decoded
            );
        }
    }
}
