//! Runs a compiled program inside a Rust application that offers it one host
//! function and one host event.
//!
//! ```text
//! nexac compile --out app.nxb crates/nexa-vm/examples/embed.nxpp
//! cargo run -p nexa-vm --example embed -- app.nxb
//! ```

use nexa_vm::{
    linker::Program,
    vm::{Execution, Limits, Vm},
    Result, Value,
};

fn main() -> Result<()> {
    let path = std::env::args().nth(1).ok_or("usage: embed FILE.nxb")?;
    let app = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;

    // The program says what it needs. The application names what it implements;
    // linking fails if the program needs anything else.
    let required = Program::requirements(&app, &[])?;
    let host = required.offer(&["app::Double"], &[], &["app::Add"])?;
    let program = Program::link_with_registry(&app, &[], &host)?;

    let mut vm = Vm::new(program, Limits::default())?;
    if let Some(double) = host.named_function("app", "Double") {
        vm.register_host_override(double, |request| match request.args[..] {
            [Value::Int(n)] => Ok(Some(Value::Int(n.checked_mul(2).ok_or("overflow")?))),
            _ => Err("app::Double takes one int".into()),
        })?;
    }

    // Call an exported function and answer its host calls.
    let listen = vm
        .entry("Listen")
        .ok_or("the program does not export Listen")?;
    run(&mut vm, listen, &[])?;
    let twice = vm
        .entry("Twice")
        .ok_or("the program does not export Twice")?;
    println!("Twice(21) = {:?}", run(&mut vm, twice, &[Value::Int(21)])?);

    // Emit a host event; its handler runs when the VM is polled.
    vm.emit_host_event("app::Add", &[Value::Int(5)])?;
    while let Some(step) = vm.poll()? {
        finish(&mut vm, step)?;
    }
    let total = vm
        .entry("Total")
        .ok_or("the program does not export Total")?;
    println!("Total() = {:?}", run(&mut vm, total, &[])?);
    Ok(())
}

fn run(vm: &mut Vm, entry: nexa_vm::Id, args: &[Value]) -> Result<Option<Value>> {
    let step = vm.start(entry, args)?;
    finish(vm, step)
}

/// Continues until the current execution completes.
fn finish(vm: &mut Vm, mut step: Execution) -> Result<Option<Value>> {
    loop {
        step = match step {
            Execution::Completed(value) => return Ok(value),
            Execution::AwaitingHost(request) => vm
                .dispatch_host_override(&request)?
                .ok_or("the program called a function without an implementation")?,
            Execution::Paused => vm.resume_execution()?,
            other => return Err(format!("unsupported step: {other:?}")),
        };
    }
}
