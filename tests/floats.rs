//! Width-specific float values use the existing typed instruction set.
#![cfg(feature = "runtime")]
use nexa::{
    linker::Program,
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

fn parse(w: FloatWidth, text: &str) -> Value {
    float::parse(&Type::Float(w), text).unwrap()
}
fn compile(source: &str) -> Result<Module> {
    compiler::compile_named_for_language(
        &[source],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
}

#[test]
fn float_widths_wire_and_arithmetic() {
    for w in FloatWidth::ALL {
        let ty = Type::Float(w);
        let zero = Value::zero(ty.clone());
        let mut wire = vec![];
        binary::append_value(&mut wire, &zero);
        assert_eq!(wire.len(), 1 + w.bytes());
        assert_eq!(wire[0], w.tag());
        assert_eq!(binary::read_values(&wire).unwrap(), vec![zero.clone()]);
        // Wire interpretation remains available even when guest arithmetic is excluded.
        if !w.enabled() {
            continue;
        }
        let a = parse(w, "1.5");
        let b = parse(w, "0.5");
        for (op, expected) in [
            (Op::Add(Type::Float(w)), "2"),
            (Op::Sub(Type::Float(w)), "1"),
            (Op::Mul(Type::Float(w)), "0.75"),
            (Op::Div(Type::Float(w)), "3"),
            (Op::Rem(Type::Float(w)), "0"),
        ] {
            assert_eq!(
                data_ops::numeric_binary(&op, a.clone(), b.clone()).unwrap(),
                parse(w, expected)
            );
        }
        assert_eq!(
            data_ops::numeric_binary(&Op::Lt(Type::Float(w)), b.clone(), a.clone()).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(data_ops::negate(a.clone()).unwrap(), parse(w, "-1.5"));
        assert!(data_ops::numeric_binary(&Op::Div(Type::Float(w)), a, zero).is_err());
        *wire.last_mut().unwrap() = 0x80;
        assert!(binary::read_values(&wire).is_err());
    }
}

#[test]
fn rounding_and_large_precision_are_not_binary64_emulation() {
    if FloatWidth::F8.enabled() {
        assert_eq!(parse(FloatWidth::F8, "1.125"), parse(FloatWidth::F8, "1"));
        assert_eq!(parse(FloatWidth::F8, "1.375"), parse(FloatWidth::F8, "1.5"));
        assert_eq!(
            parse(FloatWidth::F8, "0.0000152587890625"),
            float::from_bytes(FloatWidth::F8, vec![1]).unwrap()
        );
        assert!(float::parse(&Type::Float(FloatWidth::F8), "61440").is_err());
    }
    for w in [FloatWidth::F128, FloatWidth::F256, FloatWidth::F512] {
        if !w.enabled() {
            continue;
        }
        let a = parse(w, "1.000000000000000000000000000001");
        let b = parse(w, "1");
        let diff = data_ops::numeric_binary(&Op::Sub(Type::Float(w)), a, b.clone()).unwrap();
        assert_eq!(
            data_ops::numeric_binary(&Op::Lt(Type::Float(w)), Value::zero(Type::Float(w)), diff)
                .unwrap(),
            Value::Bool(true)
        );
        let huge = parse(w, "1e1000");
        assert_eq!(
            data_ops::numeric_binary(&Op::Div(Type::Float(w)), huge.clone(), huge).unwrap(),
            b
        );
    }
}

#[test]
fn float_source_and_assembly_roundtrip() {
    for w in FloatWidth::ALL {
        if !w.enabled() {
            continue;
        }
        let n = w.name();
        let source=format!("fn Main() {{}}\nexport fn Evaluate() {n} {{\n\t{n} a = 1.5;\n\t{n} b = {n}(0.5);\n\treturn a + b;\n}}\n");
        let m = compile(&source).unwrap();
        let bytes = binary::encode(&m).unwrap();
        assert_eq!(binary::decode(&bytes).unwrap(), m);
        let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
        assert_eq!(vm.invoke("Evaluate", &[]).unwrap(), Some(parse(w, "2")));
        assert!(compiler::compile_with_feature_profile(
            &[&source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &[n.into()]
        )
        .is_err());
        if !cfg!(feature = "without-assembly") {
            let asm=format!("fn Main() -> void {{ Return; }}\nexport fn Read() -> {n} {{ Const {n} 1.5; Return; }}");
            let m = compiler::assembly::compile(
                &[&asm],
                false,
                None,
                &[],
                &contracts::Registry::default(),
                None,
            )
            .unwrap();
            let bytes = binary::encode(&m).unwrap();
            let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
            assert_eq!(vm.invoke("Read", &[]).unwrap(), Some(parse(w, "1.5")));
        }
    }
}
