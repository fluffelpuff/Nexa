//! Updates of collections in locals: `v[k] = x`, `v[i][k] = x`,
//! `v = append(v, x)` and `v[i] = append(v[i], x)` take the collection out of
//! the local (`TakeLocal`, `TakeIndex`), change it in place when nothing else
//! shares it and store it back. A value that shares it keeps its members.
#![cfg(all(
    feature = "runtime",
    not(feature = "without-int"),
    not(feature = "without-slice"),
    not(feature = "without-array"),
    not(feature = "without-map")
))]
use std::sync::Arc;

use nexa::{
    linker::Program,
    vm::{Execution, Limits, Vm},
    *,
};
use nexa_compiler::compiler;

const SOURCE: &str = "fn Main() {}

export fn Shared() int {
\tint[] v = int[]{1, 2, 3};
\tint[] w = v;
\tv[1] = 7;
\tv = append(v, 4);
\treturn v[1] * 1000 + w[1] * 100 + len(v) * 10 + len(w);
}

export fn Nested() int {
\tint[][] g = int[][]{int[]{1, 2}, int[]{3}};
\tint[][] h = g;
\tint[] row = g[1];
\tint i = 0;
\tg[i][1] = 5;
\tg[1] = append(g[1], 9);
\treturn g[0][1] * 10000 + h[0][1] * 1000 + g[1][1] * 100 + len(h[1]) * 10 + len(row);
}

export fn Maps() int {
\tmap[string, int] m = map[string, int]{\"m\": 1};
\tmap[string, int] before = m;
\tm[\"z\"] = 26;
\tm[\"a\"] = 1;
\tm[\"m\"] = 13;
\tint total = 0;
\tfor string k, int v = range m {
\t\ttotal = total * 100 + v;
\t}
\treturn total * 100 + unwrap(before[\"m\"]) * 10 + len(before);
}

export fn Array() int {
\tint[3] a = int[3]{1, 2, 3};
\tint[3] b = a;
\ta[2] = a[0] + a[1];
\treturn a[2] * 10 + b[2];
}

export fn Grow(int n) int {
\tint[] v = int[]{};
\tfor int i = 0; i < n; i++ {
\t\tv = append(v, i);
\t}
\tfor int i = 0; i < n; i++ {
\t\tv[i] = v[i] * 2;
\t}
\treturn v[n - 1];
}

export fn Outside(int i) int {
\tint[][] g = int[][]{int[]{1}};
\tg[i][0] = 2;
\treturn g[0][0];
}
";

fn module() -> Module {
    compiler::compile_named_for_language(
        &[SOURCE],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap_or_else(|e| panic!("{e}"))
}

fn call(name: &str, args: &[Value]) -> std::result::Result<Option<Value>, String> {
    let bytes = binary::encode(&module()).unwrap();
    let mut vm = Vm::new(Program::link(&bytes, &[]).unwrap(), Limits::default()).unwrap();
    let id = vm.entry(name).unwrap();
    let mut execution = vm.start(id, args);
    loop {
        match execution {
            Ok(Execution::Paused) => execution = vm.resume_execution(),
            Ok(Execution::Completed(value)) => return Ok(value),
            Ok(other) => panic!("unexpected execution state {other:?}"),
            Err(error) => return Err(error),
        }
    }
}

#[test]
fn values_that_share_a_collection_keep_their_members() {
    // v = [1, 7, 3, 4], w = [1, 2, 3].
    assert_eq!(call("Shared", &[]), Ok(Some(Value::Int(7243))));
    // g = [[1, 5], [3, 9]], h = [[1, 2], [3]], row = [3].
    assert_eq!(call("Nested", &[]), Ok(Some(Value::Int(52911))));
    // m ordered a, m, z = 1, 13, 26; before = {m: 1}.
    assert_eq!(call("Maps", &[]), Ok(Some(Value::Int(1_132_611))));
    assert_eq!(call("Array", &[]), Ok(Some(Value::Int(33))));
}

#[test]
fn updates_take_the_collection_out_of_the_local() {
    let module = module();
    let code = |name: &str| {
        module
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .code
            .clone()
    };
    for name in ["Shared", "Nested", "Maps", "Array", "Grow"] {
        let code = code(name);
        let takes = code
            .iter()
            .filter(|op| matches!(op, Op::TakeLocal(_)))
            .count();
        let expected = match name {
            "Shared" => 2,
            "Nested" => 2,
            "Maps" => 3,
            "Array" => 1,
            _ => 2,
        };
        assert_eq!(takes, expected, "{name}: {code:?}");
    }
    // Neither update in Nested reads the inner slice with `Index`.
    let nested = code("Nested");
    let first = nested
        .iter()
        .position(|op| matches!(op, Op::TakeLocal(_)))
        .unwrap();
    let last = nested
        .iter()
        .rposition(|op| *op == Op::StoreLocal(0))
        .unwrap();
    assert!(!nested[first..last].contains(&Op::Index), "{nested:?}");
    assert_eq!(nested.iter().filter(|op| **op == Op::TakeIndex).count(), 2);
}

#[test]
fn a_slice_grows_and_changes_in_place() {
    assert_eq!(
        call("Grow", &[Value::Int(5000)]),
        Ok(Some(Value::Int(9998)))
    );
    let ty = Type::Slice(Arc::new(Type::Int));
    let mut slice = Value::make(ty.clone(), vec![]).unwrap();
    let Value::Sequence(_, first) = &slice else {
        unreachable!()
    };
    let start = Arc::as_ptr(first);
    for i in 0..1000 {
        slice = slice.push(Value::Int(i)).unwrap();
        slice = slice.set(Value::Int(i), Value::Int(i * 2)).unwrap();
    }
    let Value::Sequence(_, items) = &slice else {
        unreachable!()
    };
    assert_eq!(Arc::as_ptr(items), start);
    assert_eq!(items.len(), 1000);
    assert_eq!(items[999], Value::Int(1998));
    // A shared slice is copied; the other value keeps its members.
    let other = slice.clone();
    let changed = slice.set(Value::Int(0), Value::Int(-1)).unwrap();
    assert_eq!(other.index(&Value::Int(0)).unwrap(), Value::Int(0));
    assert_eq!(changed.index(&Value::Int(0)).unwrap(), Value::Int(-1));
}

#[test]
fn map_keys_are_found_by_binary_search() {
    let ty = Type::Map(Arc::new(Type::Int), Arc::new(Type::Int));
    let mut map = Value::make(ty, vec![]).unwrap();
    // Insert keys out of order; members stay ordered and every key is found.
    for i in 0..500i64 {
        let key = (i * 7919) % 500;
        map = map.set(Value::Int(key), Value::Int(key * 3)).unwrap();
    }
    map.validate().unwrap();
    for key in 0..500 {
        let found = map.index(&Value::Int(key)).unwrap();
        let Value::Optional(_, Some(value)) = found else {
            panic!("key {key} missing")
        };
        assert_eq!(*value, Value::Int(key * 3));
    }
    let Value::Optional(_, missing) = map.index(&Value::Int(500)).unwrap() else {
        unreachable!()
    };
    assert!(missing.is_none());
    // A key of another type is never found.
    let Value::Optional(_, other) = map.index(&Value::Bool(true)).unwrap() else {
        unreachable!()
    };
    assert!(other.is_none());
    assert_eq!(map.len().unwrap(), 500);
}

#[test]
fn an_update_out_of_range_fails() {
    assert_eq!(call("Outside", &[Value::Int(0)]), Ok(Some(Value::Int(2))));
    for i in [1, -1] {
        let error = call("Outside", &[Value::Int(i)]).unwrap_err();
        assert!(error.starts_with("index out of range"), "{error}");
    }
}

/// NexaAssembly for `f(int[] v)`: `body` is the code before `Return`.
fn assembly(body: &str) -> Result<Module> {
    let source = format!(
        "fn Main() -> void {{ Return; }}\nexport fn F([]int, int) -> []int {{\n{body}\nLoadLocal 0;\nReturn;\n}}\n"
    );
    let module = compiler::assembly::compile(
        &[source.as_str()],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        None,
    )?;
    Program::link(&binary::encode(&module)?, &[])?;
    Ok(module)
}

#[test]
fn the_verifier_accepts_only_complete_updates() {
    assembly("TakeLocal 0; LoadLocal 1; Const 5; SetIndex; StoreLocal 0;").unwrap();
    assembly("TakeLocal 0; Const 5; Append; StoreLocal 0;").unwrap();
    let rejected = [
        // The local is never stored again.
        "TakeLocal 0; LoadLocal 1; Const 5; SetIndex; Pop;",
        // The taken local is read before it is stored again.
        "TakeLocal 0; LoadLocal 0; Const 5; SetIndex; StoreLocal 0;",
        // Stored into another local.
        "TakeLocal 0; LoadLocal 1; Const 5; SetIndex; StoreLocal 1;",
        // A member is taken out and never put back.
        "LoadLocal 0; LoadLocal 1; TakeIndex; Pop; Pop; Pop;",
        // Only a constant or another local may give a key or value.
        "TakeLocal 0; LoadLocal 1; LoadLocal 1; Const 1; Add int; SetIndex; StoreLocal 0;",
    ];
    for body in rejected {
        let error = assembly(body).expect_err(body);
        assert!(
            error.contains("TakeLocal") || error.contains("TakeIndex"),
            "{body}: {error}"
        );
    }
}
