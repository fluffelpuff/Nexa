//! Dependency-free deterministic fuzz corpus. Increase NEXA_FUZZ_CASES for longer runs.
use nexa::*;
use nexa_compiler::compiler;
/// Deterministic mutation generator; not suitable for cryptographic randomness.
struct Rng(u64);
impl Rng {
    /// Advances the deterministic xorshift generator in place. Returns its state converted to
    /// `usize`; mutates only the generator.
    fn next(&mut self) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as usize
    }
}

/// Reads `NEXA_FUZZ_CASES` and returns a bounded `usize` iteration count. Defaults to 2048 for an
/// absent or invalid value and clamps the result to 1 through 1,000,000.
fn cases() -> usize {
    std::env::var("NEXA_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(2048)
        .clamp(1, 1_000_000)
}

/// Checks raw bytes `raw` (`&[u8]`) accepted by the decoder also verify and round-trip. Returns
/// `()`; ignores rejected input and panics on any invariant violation.
fn check(raw: &[u8]) {
    if let Ok(module) = binary::decode(raw) {
        verifier::verify(&module).expect("decoder accepted invalid bytecode");
        let encoded = binary::encode(&module).expect("valid module must encode");
        assert_eq!(binary::decode(&encoded).unwrap(), module);
    }
}

/// Mutates two valid UI and event binaries using a deterministic seed and checks verifier and
/// round-trip invariants for every accepted mutation.
#[test]
fn seeded_binary_fuzz() {
    let reg = contracts::parse(include_str!("fixtures/examples/ui.rows")).unwrap();
    let seed = compiler::compile_with_registry(
        &[include_str!("../examples/windows/Main.nxsh")],
        false,
        &[],
        &reg,
    )
    .unwrap();
    let valid = binary::encode(&seed).unwrap();
    let event_seed = compiler::compile_with_registry(
        &[include_str!("../examples/event-arguments/Main.nxsh")],
        false,
        &[],
        &reg,
    )
    .unwrap();
    let event_valid = binary::encode(&event_seed).unwrap();
    let mut rng = Rng(0xd1b54a32d192ed03);
    // Alternate seed modules so mutation coverage includes both windows and explicit event arguments.
    for i in 0..cases() {
        let mut raw = if i % 2 == 0 {
            valid.clone()
        } else {
            event_valid.clone()
        };
        match rng.next() % 5 {
            0 => {
                let i = rng.next() % raw.len();
                raw.truncate(i);
            }
            1 => {
                for _ in 0..(1 + rng.next() % 8) {
                    let i = rng.next() % raw.len();
                    raw[i] ^= 1 + (rng.next() % 255) as u8;
                }
            }
            2 => {
                let i = rng.next() % raw.len();
                let n = (rng.next() % 32).min(raw.len() - i);
                raw.drain(i..i + n);
            }
            3 => {
                let i = rng.next() % raw.len();
                let b = (0..rng.next() % 64)
                    .map(|_| rng.next() as u8)
                    .collect::<Vec<_>>();
                raw.splice(i..i, b);
            }
            _ => {
                raw = (0..rng.next() % 4096).map(|_| rng.next() as u8).collect();
            }
        }
        check(&raw);
    }
}

/// Rejects trailing bytes and malformed nested types while accepting deep valid types.
#[test]
fn decoder_type_depth_and_trailing_bytes() {
    let reg = contracts::parse("component - testRoot").unwrap();
    let module = compiler::compile_with_registry(
        &["component Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n"],
        false,
        &[],
        &reg,
    )
    .unwrap();
    let mut raw = binary::encode(&module).unwrap();
    raw.resize((8 * 1024 * 1024) + 1, 0);
    assert!(binary::decode(&raw).is_err());
    let mut ty = Type::Int;
    let mut invalid = Type::Map(
        std::sync::Arc::new(Type::Float64),
        std::sync::Arc::new(Type::Int),
    );
    for _ in 0..20 {
        ty = Type::Slice(std::sync::Arc::new(ty));
        invalid = Type::Slice(std::sync::Arc::new(invalid));
    }
    assert!(ty.validate().is_ok());
    assert!(invalid.validate().is_err());
}

/// Mutates source bytes using a fixed seed, compiling valid UTF-8 candidates and checking verifier
/// and binary invariants for accepted programs.
#[test]
fn seeded_source_fuzz() {
    let r = contracts::parse(include_str!("fixtures/examples/ui.rows")).unwrap();
    let valid = include_str!("../examples/windows/Main.nxsh").as_bytes();
    let mut rng = Rng(0x61c8864680b583eb);
    for _ in 0..cases().min(10000) {
        let mut raw = valid.to_vec();
        let i = rng.next() % raw.len();
        match rng.next() % 3 {
            0 => raw.truncate(i),
            1 => raw[i] = (rng.next() % 95 + 32) as u8,
            _ => {
                raw.insert(i, (rng.next() % 95 + 32) as u8);
            }
        }
        if let Ok(source) = std::str::from_utf8(&raw) {
            if let Ok(module) = compiler::compile_with_registry(&[source], false, &[], &r) {
                verifier::verify(&module).unwrap();
                check(&binary::encode(&module).unwrap());
            }
        }
    }
}
