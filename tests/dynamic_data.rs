//! The dynamic data section: `HasChunk`, `ReadChunk` and changes by the host.
#![cfg(all(feature = "runtime", not(feature = "without-int")))]
use nexa::{
    binary::dynamic_section,
    linker::Program,
    vm::{Limits, Vm},
    *,
};
use nexa_compiler::compiler;

const APP: &str = "fn Main() {}

export fn Has(int id) bool {
\treturn HasChunk(id);
}

export fn Read(int id) string {
\tbyte[] data, error err = ReadChunk(id);
\tif err != nil {
\t\treturn errorMessage(err);
\t}
\tif len(data) == 5 {
\t\treturn \"five\";
\t}
\treturn \"two\";
}
";

fn program(size: Option<u64>) -> Vec<u8> {
    let module = compiler::compile_named_for_language(
        &[APP],
        false,
        None,
        &[],
        &contracts::Registry::default(),
        Language::PlusPlus,
    )
    .unwrap();
    let bytes = binary::encode(&module).unwrap();
    match size {
        Some(size) => dynamic_section::enable(&bytes, size).unwrap(),
        None => bytes,
    }
}

fn vm(bytes: &[u8]) -> Vm {
    Vm::new(Program::link(bytes, &[]).unwrap(), Limits::default()).unwrap()
}

fn read(vm: &mut Vm, id: i64) -> Value {
    vm.invoke("Read", &[Value::Int(id)]).unwrap().unwrap()
}

fn has(vm: &mut Vm, id: i64) -> Value {
    vm.invoke("Has", &[Value::Int(id)]).unwrap().unwrap()
}

#[test]
fn chunks_written_into_the_file_are_read_by_the_program() {
    let file = program(Some(256));
    let mut data = dynamic_section::read(&file).unwrap().unwrap();
    data.write(5, b"hello").unwrap();
    let file = dynamic_section::replace(&file, &data).unwrap();
    let mut vm = vm(&file);
    assert_eq!(has(&mut vm, 5), Value::Bool(true));
    assert_eq!(read(&mut vm, 5), Value::text("five").unwrap());
    assert_eq!(has(&mut vm, 6), Value::Bool(false));
    assert_eq!(read(&mut vm, 6), Value::text("no chunk with id 6").unwrap());
    assert_eq!(
        read(&mut vm, -1),
        Value::text("chunk id -1 is outside 0 to 65535").unwrap()
    );
}

#[test]
fn a_host_change_is_seen_by_the_running_program() {
    let mut vm = vm(&program(Some(64)));
    let mut data = vm.dynamic_data().unwrap().clone();
    data.write(1, &[1, 2]).unwrap();
    vm.set_dynamic_data(data).unwrap();
    assert_eq!(read(&mut vm, 1), Value::text("two").unwrap());
    let other = dynamic_section::read(&program(Some(32))).unwrap().unwrap();
    assert!(vm.set_dynamic_data(other).is_err());
}

#[test]
fn damage_and_missing_sections_are_reported_not_fatal() {
    let mut file = program(Some(64));
    let last = file.len() - 1;
    file[last] ^= 0x55;
    let mut vm = vm(&file);
    assert_eq!(has(&mut vm, 0), Value::Bool(false));
    assert_eq!(
        read(&mut vm, 0),
        Value::text("dynamic data section is corrupted").unwrap()
    );
    let mut plain = vm_without_section();
    assert_eq!(
        read(&mut plain, 0),
        Value::text("the program has no dynamic data section").unwrap()
    );
}

fn vm_without_section() -> Vm {
    vm(&program(None))
}

#[test]
fn chunk_functions_are_checked_by_the_compiler() {
    let compile = |source: &str| {
        compiler::compile_named_for_language(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
        )
    };
    assert!(compile("fn Main() {\n\tbool b = HasChunk(\"x\");\n}\n").is_err());
    assert!(compile("fn Main() {\n\tbool b = HasChunk(1, 2);\n}\n").is_err());
    assert!(compile("fn HasChunk(int id) bool {\n\treturn true;\n}\nfn Main() {}\n").is_err());
}
