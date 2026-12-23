//! Native development host. Network operations use trusted host providers.
use nexa::{
    contracts::Registry,
    vm::{Execution, HostCapabilities, HostRequest, Vm},
    *,
};
use std::io::{self, BufRead, IsTerminal, Write};
mod char_input;
use super::{execution_host::ExecutionHost, nsi_loader::Providers};

const DEMO: &str = "function - demo Double int int\nfunction - demo Notify int -\nfunction - demo TryDouble int (int,error)\n";

/// Converts an I/O error `e` (`io::Error`) into its human-readable `String` representation for
/// the Nexa error type.
fn io_error(e: io::Error) -> String {
    e.to_string()
}

/// Formats runtime value `v` (`&Value`) for console display.
///
/// Returns a `String`, recursively formatting tuples and using debug escaping for strings and
/// error messages to avoid emitting their raw control characters. Does not mutate the value or
/// write to the terminal.
fn display(v: &Value) -> String {
    match v {
        Value::Int(i) => i.to_string(),
        Value::Byte(i) => i.to_string(),
        Value::Enum(Type::Enum(_, _, members), number) => members
            .iter()
            .find(|(_, n)| n == number)
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| number.to_string()),
        Value::Float64(i) => f64::from_bits(*i).to_string(),
        Value::Float(w, bytes) => nexa::float::text(*w, bytes),
        Value::Bool(b) => b.to_string(),
        Value::String(s) => format!("{s:?}"),
        Value::Error(None) => "nil".into(),
        Value::Error(Some(s)) => format!("error({s:?})"),
        Value::Tuple(_, vs) => format!(
            "({})",
            vs.iter().map(display).collect::<Vec<_>>().join(", ")
        ),
        v => format!("{v:?}"),
    }
}

/// Parses console argument `text` (`&str`) according to the ordered `types` (`&[Type]`).
///
/// Returns `Result<Vec<Value>>` with one value per expected type. A single argument retains the
/// entire input; multiple arguments must be tab-separated. Rejects mismatched arity, invalid
/// scalar values, invalid or oversized hexadecimal byte sequences and unsupported aggregate
/// types.
fn values(types: &[Type], text: &str) -> Result<Vec<Value>> {
    // Preserve embedded whitespace in a single argument; use tabs only for multiple arguments.
    let parts: Vec<&str> = match types.len() {
        0 if text.is_empty() => vec![],
        0 => return Err("no arguments expected".into()),
        1 => vec![text],
        _ => text.split('\t').collect(),
    };
    if parts.len() != types.len() {
        return Err("separate multiple arguments with TAB".into());
    }
    parts
        .iter()
        .zip(types)
        .map(|(s, t)| match t {
            Type::String => Value::text(s),
            Type::Byte => s
                .parse::<u8>()
                .map(Value::Byte)
                .map_err(|_| "expected byte".into()),
            Type::Float64 => Value::float(s.parse::<f64>().map_err(|_| "expected float64")?),
            Type::Float(_) => nexa::float::parse(t, s),
            Type::Slice(e) if **e == Type::Byte => {
                let b = s.as_bytes();
                // Check the decoded size before allocating a byte collection.
                if b.len() % 2 != 0 {
                    return Err("expected bounded hex byte sequence".into());
                }
                let vals = b
                    .chunks_exact(2)
                    .map(|p| {
                        let h = (p[0] as char).to_digit(16).ok_or("invalid hex digit")?;
                        let l = (p[1] as char).to_digit(16).ok_or("invalid hex digit")?;
                        Ok(Value::Byte(((h << 4) | l) as u8))
                    })
                    .collect::<Result<Vec<_>>>()?;
                Value::make(t.clone(), vals)
            }
            Type::Int => s
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|_| "expected int".into()),
            Type::Enum(_, _, members) => {
                let number =
                    if let Some((_, n)) = members.iter().find(|(name, _)| name.as_str() == *s) {
                        *n
                    } else {
                        s.parse::<i64>().map_err(|_| "expected enum member")?
                    };
                Value::enum_value(t.clone(), number)
            }
            Type::Bool => s
                .parse::<bool>()
                .map(Value::Bool)
                .map_err(|_| "expected true or false".into()),
            Type::Error => {
                if *s == "nil" {
                    Ok(Value::Error(None))
                } else {
                    Value::text(s).map(|v| match v {
                        Value::String(s) => Value::Error(Some(s)),
                        _ => unreachable!(),
                    })
                }
            }
            _ => Err("aggregate console arguments require a Nexa function wrapper".into()),
        })
        .collect()
}

/// Splits command text `s` (`&str`) into its first word and remaining text after skipping
/// leading spaces and tabs.
///
/// Returns `(&str, &str)` borrowed from the original string, preserving the remainder after the
/// first delimiter.
///
/// Returns an empty remainder when no delimiter exists.
fn split_word(s: &str) -> (&str, &str) {
    let s = s.trim_start_matches([' ', '\t']);
    match s.find([' ', '\t']) {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    }
}

/// Execute only the built-in text contract in the native host.
pub(super) fn text_response(
    request: &HostRequest,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> Result<Option<Value>> {
    match (request.function.get(), request.args.as_slice()) {
        (text_host::PRINT, [Value::String(text)]) => {
            write!(out, "{text}")
                .and_then(|_| out.flush())
                .map_err(io_error)?;
            Ok(None)
        }
        (text_host::PRINT_LINE, [Value::String(text)]) => {
            writeln!(out, "{text}")
                .and_then(|_| out.flush())
                .map_err(io_error)?;
            Ok(None)
        }
        (text_host::READ_LINE, []) => {
            out.flush().map_err(io_error)?;
            let mut line = String::new();
            if input.read_line(&mut line).map_err(io_error)? == 0 {
                return Err("text input ended".into());
            }
            Ok(Some(Value::text(line.trim_end_matches(['\r', '\n']))?))
        }
        (text_host::READ_CHAR | text_host::READ_KEY, []) => {
            out.flush().map_err(io_error)?;
            let echo = request.function.get() == text_host::READ_CHAR;
            let text =
                char_input::read(input, io::stdin().is_terminal(), echo).map_err(io_error)?;
            Ok(Some(Value::text(&text)?))
        }
        _ => Err("invalid text host request".into()),
    }
}

/// Service a native execution turn using the existing typed text protocol.
/// A turn that used up its instruction quantum is resumed, so a program runs
/// until it finishes. The interactive console uses its own manual driver.
fn finish_text(
    vm: &mut dyn ExecutionHost,
    mut result: Execution,
    input: &mut impl BufRead,
    out: &mut impl Write,
    providers: &mut Providers,
) -> Result<Option<Execution>> {
    loop {
        let Some(next) = vm.forward(result)? else {
            return Ok(None);
        };
        result = next;
        match result {
            Execution::Completed(_) | Execution::AwaitingStack => return Ok(Some(result)),
            Execution::Paused => match vm.resume_execution()? {
                Some(next) => result = next,
                None => return Ok(None),
            },
            Execution::AwaitingNSI(request) => match providers.start_request(vm, &request)? {
                Some(next) => result = next,
                None => return Ok(None),
            },
            Execution::AwaitingHost(request) => {
                let response = if text_host::is_text(request.function) {
                    text_response(&request, input, out)
                } else if nexa::stdlib::external(request.function) {
                    match providers.start_network(vm, &request)? {
                        Some(next) => {
                            result = next;
                            continue;
                        }
                        None => return Ok(None),
                    }
                } else {
                    Err("host response required; use start/resume".into())
                };
                match response {
                    Ok(value) => match vm.resume(request.sequence, value)? {
                        Some(next) => result = next,
                        None => return Ok(None),
                    },
                    Err(error) => {
                        vm.reject(request.sequence)?;
                        return Err(error);
                    }
                }
            }
        }
    }
}

/// Drive a logic-only application to scheduler idle. Pending NSI requests
/// remain with the provider driver while other eligible scheduler turns run.
/// Only directly started entry turns may supply the explicit entry's result.
fn drain_text(
    vm: &mut dyn ExecutionHost,
    mut awaiting_entry: bool,
    mut drain_after_entry: bool,
    input: &mut impl BufRead,
    out: &mut impl Write,
    providers: &mut Providers,
) -> Result<Option<Value>> {
    let mut first_failure = None;
    let mut entry_result = None;
    loop {
        let mut progressed = false;
        let subscribed = providers.poll_events(vm.vm_mut())?;
        // Give both the scheduler and the provider a chance on every pass.
        for provider in [false, true] {
            if !awaiting_entry && !drain_after_entry && !subscribed {
                break;
            }
            let turn = if provider {
                providers.poll_requests(vm)
            } else {
                vm.poll()
            };
            let result = match turn {
                Ok(Some(turn)) => {
                    progressed = true;
                    finish_text(vm, turn, input, out, providers)
                }
                Ok(None) => continue,
                Err(error) => Err(error),
            };
            match result {
                Ok(Some(Execution::Completed(value)))
                    if awaiting_entry && vm.vm().last_turn_is_entry() =>
                {
                    awaiting_entry = false;
                    entry_result = value;
                    drain_after_entry |= vm.vm().system_subscriptions().next().is_some();
                }
                Ok(Some(Execution::AwaitingStack))
                    if awaiting_entry && vm.vm().last_turn_is_entry() =>
                {
                    if !drain_after_entry {
                        return Err(
                            "entry has a pending join; use the interactive console and poll".into(),
                        );
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    // Preserve existing stack-failure draining behavior.
                    if !vm.vm_mut().take_vstack_failure() {
                        return Err(error);
                    }
                    if first_failure.is_none() {
                        first_failure = Some(error);
                    }
                    progressed = true;
                }
            }
        }
        if !awaiting_entry && !drain_after_entry && !subscribed {
            break;
        }
        progressed |= vm.take_progress();
        if progressed {
            continue;
        }
        if providers.has_pending_calls() || (subscribed && first_failure.is_none()) {
            Providers::wait_for_event();
            continue;
        }
        break;
    }
    if let Some(error) = first_failure {
        return Err(error);
    }
    if awaiting_entry {
        return Err("entry is still waiting for a virtual stack; no eligible work".into());
    }
    Ok(entry_result)
}

/// Run a virtual NX# root on the existing scheduler without loading a renderer.
/// The application remains alive while timers or subscribed/pending work exist.
pub(super) fn run_virtual(vm: &mut dyn ExecutionHost, providers: &mut Providers) -> Result<()> {
    vm.vm_mut().mount()?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut out = stdout.lock();
    let result = (|| -> Result<()> {
        update(vm.vm_mut())?;
        let mut clock = std::time::Instant::now();
        loop {
            let elapsed = clock.elapsed().as_millis().min(u32::MAX as u128) as u32;
            if elapsed != 0 {
                clock += std::time::Duration::from_millis(elapsed.into());
                vm.vm_mut().advance_time(elapsed)?;
            }
            let subscribed = providers.poll_events(vm.vm_mut())?;
            let mut progressed = false;
            for provider in [false, true] {
                if let Some(turn) = if provider {
                    providers.poll_requests(vm)?
                } else {
                    vm.poll()?
                } {
                    finish_text(vm, turn, &mut input, &mut out, providers)?;
                    update(vm.vm_mut())?;
                    progressed = true;
                }
            }
            if vm.take_progress() {
                update(vm.vm_mut())?;
                progressed = true;
            }
            if progressed {
                continue;
            }
            if subscribed || providers.has_pending_calls() || vm.vm().has_pending_timers() {
                Providers::wait_for_event();
                continue;
            }
            if vm.vm().has_pending_stack_joins() {
                return Err(
                    "virtual component is waiting for a virtual stack; no eligible work".into(),
                );
            }
            return Ok(());
        }
    })();
    let cleanup = vm
        .vm_mut()
        .unmount()
        .and_then(|_| update(vm.vm_mut()))
        .and_then(|_| providers.prune_calls(vm.vm()));
    result.and(cleanup)
}

/// Run a native entry with text I/O and drain committed logic-only work.
pub(super) fn invoke_text(
    vm: &mut dyn ExecutionHost,
    bytes: &[u8],
    entry: &str,
    args: &[Value],
    providers: &mut Providers,
) -> Result<Option<Value>> {
    let module = binary::decode(bytes)?;
    let f = module
        .functions
        .iter()
        .find(|f| f.exported && f.name == entry)
        .ok_or("unknown app entry")?;
    let turn = vm.start(f.id, args)?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut out = stdout.lock();
    let drain_after_entry = module.language == Language::PlusPlus;
    let first = match turn {
        Some(turn) => finish_text(vm, turn, &mut input, &mut out, providers)?,
        None => None,
    };
    match first {
        Some(Execution::Completed(value)) => {
            if drain_after_entry || vm.vm().system_subscriptions().next().is_some() {
                drain_text(vm, false, true, &mut input, &mut out, providers)?;
            }
            Ok(value)
        }
        Some(Execution::AwaitingStack) if drain_after_entry => {
            drain_text(vm, true, true, &mut input, &mut out, providers)
        }
        Some(Execution::AwaitingStack) => {
            Err("entry has a pending join; use the interactive console and poll".into())
        }
        None => drain_text(vm, true, drain_after_entry, &mut input, &mut out, providers),
        _ => Err("unexpected native execution outcome".into()),
    }
}

/// Processes `result` (`Execution`) from `vm` (`&mut Vm`) until completion or a manually
/// handled host request. `demo` (`&Registry`) defines permitted demo functions; `manual`
/// (`bool`) selects manual replies; `out` (`&mut impl Write`) receives results and
/// notifications.
///
/// Returns `Result<()>`. May resume or reject host requests and print
/// output. Propagates VM, contract, arithmetic and I/O errors; effects already performed are
/// not rolled back by this function.
fn finish(
    vm: &mut Vm,
    mut result: Execution,
    demo: &Registry,
    manual: bool,
    out: &mut impl Write,
    input: &mut impl BufRead,
    providers: &mut Providers,
) -> Result<()> {
    loop {
        match result {
            Execution::Completed(value) => {
                if let Some(v) = value {
                    writeln!(out, "=> {}", display(&v)).map_err(io_error)?;
                }
                return Ok(());
            }
            Execution::AwaitingStack => {
                writeln!(out, "[waiting for virtual stack] use poll").map_err(io_error)?;
                return Ok(());
            }
            Execution::Paused => {
                writeln!(out, "[paused] use continue or cancel 0").map_err(io_error)?;
                return Ok(());
            }
            Execution::AwaitingNSI(request) => match providers.start_request(vm, &request)? {
                Some(next) => result = next,
                None => {
                    writeln!(out, "[await NSI {}]", request.sequence).map_err(io_error)?;
                    return Ok(());
                }
            },
            Execution::AwaitingHost(request) => {
                update(vm)?;
                if text_host::is_text(request.function) {
                    match text_response(&request, input, out) {
                        Ok(value) => {
                            result = vm.resume(request.sequence, value)?;
                            continue;
                        }
                        Err(error) => {
                            vm.reject(request.sequence)?;
                            return Err(error);
                        }
                    }
                }
                if nexa::stdlib::external(request.function) {
                    match providers.start_network(vm, &request)? {
                        Some(next) => {
                            result = next;
                            continue;
                        }
                        None => {
                            let kind = if nexa::process_contract::ProcOp::from_id(
                                request.function,
                            )
                            .is_some()
                            {
                                "process"
                            } else {
                                "network"
                            };
                            writeln!(out, "[await {kind} {}]", request.sequence)
                                .map_err(io_error)?;
                            return Ok(());
                        }
                    }
                }
                if manual {
                    if demo.function(request.function).is_none() {
                        vm.reject(request.sequence)?;
                        return Err("host handler not available".into());
                    }
                    writeln!(
                        out,
                        "[await {}] function={} args={:?}",
                        request.sequence, request.function, request.args
                    )
                    .map_err(io_error)?;
                    return Ok(());
                }
                // Validate the registered host signature before executing a built-in demo handler.
                let response = (|| -> Result<Option<Value>> {
                    let f = demo
                        .function(request.function)
                        .ok_or("host handler not available")?;
                    contracts::check_args(&f.signature.args, &request.args)?;
                    match (f.name.as_str(), request.args.as_slice()) {
                        ("Double", [Value::Int(v)]) => Ok(Some(Value::Int(
                            v.checked_mul(2).ok_or("demo.Double overflow")?,
                        ))),
                        ("TryDouble", [Value::Int(v)]) => {
                            let t = f
                                .signature
                                .result
                                .clone()
                                .ok_or("missing result contract")?;
                            let (n, err) = if let Some(n) = v.checked_mul(2) {
                                (n, Value::Error(None))
                            } else {
                                (0, Value::Error(Some("overflow".into())))
                            };
                            Ok(Some(Value::make(t, vec![Value::Int(n), err])?))
                        }
                        ("Notify", [Value::Int(v)]) => {
                            writeln!(out, "[host demo.Notify] {v}").map_err(io_error)?;
                            Ok(None)
                        }
                        _ => Err("unimplemented demo function".into()),
                    }
                })();
                match response {
                    Ok(v) => result = vm.resume(request.sequence, v)?,
                    Err(e) => {
                        vm.reject(request.sequence)?;
                        return Err(e);
                    }
                }
            }
        }
    }
}

/// A text-only host must never receive graphical patches.
fn update(vm: &mut Vm) -> Result<()> {
    if !vm.take_patches().patches.is_empty() {
        return Err("UI host required".into());
    }
    Ok(())
}

/// Starts an exported function in `vm` (`&mut Vm`) using metadata from `module` (`&Module`).
/// `name` (`&str`) selects the function by name or textual ID; `args` (`&str`) contains console
/// arguments. `demo` (`&Registry`) defines available host handlers; `manual` (`bool`) controls
/// host replies; `out` (`&mut impl Write`) receives output.
///
/// Returns `Result<()>`; propagates lookup, argument, VM, host and I/O errors. Execution can
/// mutate VM state.
#[allow(clippy::too_many_arguments)]
fn invoke(
    vm: &mut Vm,
    module: &Module,
    name: &str,
    args: &str,
    demo: &Registry,
    manual: bool,
    out: &mut impl Write,
    input: &mut impl BufRead,
    providers: &mut Providers,
) -> Result<()> {
    let f = module
        .functions
        .iter()
        .find(|f| f.exported && (f.name == name || f.id.to_string() == name))
        .ok_or("unknown exported function")?;
    let result = vm.start(f.id, &values(&f.signature.args, args)?)?;
    finish(vm, result, demo, manual, out, input, providers)
}

/// Reads a complete console line, including an optional newline, without a separate
/// size restriction. Memory allocation is controlled by the host environment.
fn read_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> Result<bool> {
    line.clear();
    Ok(input.read_until(b'\n', line).map_err(io_error)? != 0)
}
const HELP: &str = "Commands: continue | cancel SEQ | tick MS | privacy MODE/STATE | persist save/load PATH | pending | host manual/auto | reply SEQ TYPE [VALUE] | reject SEQ | call FUNCTION [ARGS] | exports | help | quit\nMultiple arguments: separate with TAB. Single string: type text directly.";
/// Starts the interactive native development console. `bytes` (`&[u8]`) contains the main
/// binary; `libs` (`&[(String, Vec<u8>)]`) contains named library binaries; `registry`
/// (`&Registry`) defines host contracts; `demo_enabled` (`bool`) enables the built-in demo
/// handlers; `entry` (`&str`) selects the initial function; `args` (`&[Value]`) supplies its
/// arguments.
///
/// Returns `Result<()>`. Links and starts a VM, reads standard input, prints results, processes
/// host requests, and permits explicit operator snapshot file operations. Initialization,
/// terminal I/O and shutdown failures propagate; command errors are generally printed and the
/// loop continues. No arbitrary application host handlers are exposed.
#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    bytes: &[u8],
    libs: &[(String, Vec<u8>)],
    registry: &Registry,
    demo_enabled: bool,
    entry: &str,
    args: &[Value],
    explicit_entry: bool,
    host: HostCapabilities,
    providers: &mut Providers,
    configure: impl FnOnce(&mut Vm) -> Result<()>,
) -> Result<()> {
    let effective = embedded::effective_registry(registry)?;
    let registry = &effective;
    let module = binary::decode(bytes)?;
    let virtual_root = !explicit_entry && module.ui.as_ref().is_some_and(|v| v.virtual_root);
    if module.ui.is_some() && !explicit_entry && !virtual_root {
        return Err("UI host required".into());
    }
    if virtual_root && !args.is_empty() {
        return Err("NX# view entry takes no arguments".into());
    }
    let demo = if demo_enabled {
        contracts::parse(DEMO)?
    } else {
        Registry::default()
    };
    // Accept only explicitly enabled demo host contracts, not arbitrary native capabilities.
    let program = linker::Program::link_with_registry(bytes, libs, registry)?;
    providers.check_program(&program)?;
    for h in program.required_host_functions() {
        if !text_host::is_text(h.id) && demo.function(h.id) != Some(h) {
            return Err(format!(
                "no native handler for {}.{}; only explicit --demo-host is supported",
                h.alias, h.name
            ));
        }
    }
    let mut vm = Vm::new_with_capabilities(program, vm::Limits::default(), host)?;
    configure(&mut vm)?;
    providers.configure_vm(&mut vm)?;
    let mut manual = false;
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut out = stdout.lock();
    writeln!(out, "Nexa local console (native Rust VM)").map_err(io_error)?;
    if virtual_root {
        vm.mount()?;
        update(&mut vm)?;
    } else {
        let f = module
            .functions
            .iter()
            .find(|f| f.exported && f.name == entry)
            .ok_or("unknown app entry")?;
        let result = vm.start(f.id, args)?;
        finish(
            &mut vm, result, &demo, manual, &mut out, &mut input, providers,
        )?;
    }
    if providers.has_pending_calls() {
        poll_console(&mut vm, &demo, manual, &mut out, &mut input, providers)?;
    } else {
        providers.poll_events(&mut vm)?;
    }
    writeln!(out, "{HELP}").map_err(io_error)?;
    let mut raw = Vec::new();
    loop {
        write!(out, "nexa> ")
            .and_then(|_| out.flush())
            .map_err(io_error)?;
        match read_line(&mut input, &mut raw) {
            Ok(false) => break,
            Ok(true) => {}
            Err(e) if e == "input line too long" => {
                writeln!(out, "error: {e}").map_err(io_error)?;
                continue;
            }
            Err(e) => return Err(e),
        }
        let line = match std::str::from_utf8(&raw) {
            Ok(s) => s.trim_end_matches(['\r', '\n']),
            Err(_) => {
                writeln!(out, "error: invalid UTF-8").map_err(io_error)?;
                continue;
            }
        };
        let (cmd, rest) = split_word(line);
        if matches!(cmd, "quit" | "exit") {
            break;
        }
        // Isolate command errors so invalid operator input does not automatically terminate the session.
        let result = (|| -> Result<()> {
            match cmd {
                "" => {}
                "help" => writeln!(out, "{HELP}").map_err(io_error)?,
                "show" | "open" | "close" | "roots" | "mount" | "unmount" | "suspend"
                | "resume" | "event" | "click" | "input" => return Err("UI host required".into()),
                "continue" => {
                    let outcome = vm.resume_execution()?;
                    finish(
                        &mut vm, outcome, &demo, manual, &mut out, &mut input, providers,
                    )?;
                }
                "cancel" => vm.cancel_task(
                    rest.trim()
                        .parse()
                        .map_err(|_| "expected request sequence")?,
                )?,
                "persist" => {
                    let (action, path) = split_word(rest);
                    if path.is_empty() {
                        return Err("persist save|load PATH".into());
                    }
                    match action {
                        "save" => {
                            let bytes = vm.persistent_snapshot()?;
                            // Avoid replacing an existing snapshot when the operator saves persistent state.
                            let mut file = std::fs::OpenOptions::new()
                                .write(true)
                                .create_new(true)
                                .open(path)
                                .map_err(io_error)?;
                            file.write_all(&bytes).map_err(io_error)?;
                            file.sync_all().map_err(io_error)?;
                            writeln!(out, "saved {} bytes", bytes.len()).map_err(io_error)?;
                        }
                        "load" => {
                            let bytes = std::fs::read(path).map_err(io_error)?;
                            vm.restore_persistent(&bytes)?;
                            writeln!(out, "persistent state restored").map_err(io_error)?;
                        }
                        _ => return Err("persist save|load PATH".into()),
                    }
                }
                "privacy" => {
                    use privacy::{PrivacyState, Signal};
                    let (kind, value) = split_word(rest);
                    let mut state = vm.privacy_state();
                    match kind {
                        "status" => {
                            writeln!(out, "privacy: {state:?}").map_err(io_error)?;
                            return Ok(());
                        },
                        "off" => state.provider = false,
                        "hide" | "redact" | "blur" | "pixelate" => return Err("UI host required".into()),
                        "focus" | "visible" | "locked" => {
                            let signal = match value.trim() {
                                "yes" => Signal::Yes,
                                "no" => Signal::No,
                                "unknown" => Signal::Unknown,
                                _ => return Err("use yes, no or unknown".into())
                            };
                            match kind {
                                "focus" => state.focused = signal,
                                "visible" => state.visible = signal,
                                _ => state.screen_locked = signal
                            }
                        },
                        "active" => state = PrivacyState {
                            provider: state.provider, focused: Signal::Yes,
                            visible: Signal::Yes, screen_locked: Signal::No
                        },
                        "inactive" => state.focused = Signal::No,
                        _ => return Err("privacy off|active|inactive|focus yes/no/unknown|visible yes/no/unknown|locked yes/no/unknown|status".into()),
                    }
                    vm.update_privacy(state);
                }
                "host" => {
                    if !demo_enabled {
                        return Err("manual host requires --demo-host".into());
                    }
                    manual = match rest.trim() {
                        "manual" => true,
                        "auto" => false,
                        _ => return Err("use host manual or host auto".into()),
                    };
                }
                "reply" => {
                    if !demo_enabled || !manual {
                        return Err("enable host manual first".into());
                    }
                    let (seq, tail) = split_word(rest);
                    let seq = seq
                        .parse::<u64>()
                        .map_err(|_| "expected request sequence")?;
                    let (ty, value) = split_word(tail);
                    let result = match ty {
                        "void" if value.is_empty() => None,
                        "int" => Some(Value::Int(value.parse().map_err(|_| "expected int")?)),
                        "bool" => Some(Value::Bool(value.parse().map_err(|_| "expected bool")?)),
                        "byte" => Some(values(&[Type::Byte], value)?.remove(0)),
                        "float64" => Some(values(&[Type::Float64], value)?.remove(0)),
                        name if FloatWidth::named(name).is_some() => Some(values(&[Type::Float(FloatWidth::named(name).unwrap())], value)?.remove(0)),
                        "[]byte" => Some(values(&[Type::Slice(std::sync::Arc::new(Type::Byte))], value)?.remove(0)),
                        "string" => Some(Value::text(value)?),
                        "error" => Some(values(&[Type::Error], value)?.remove(0)),
                        "tuple" => {
                            let t = vm.pending_result_type(seq)?.ok_or("void result")?;
                            let Type::Tuple(ts) = &t else {
                                return Err("expected tuple result contract".into());
                            };
                            Some(Value::make(t.clone(), values(ts, value)?)?)
                        },
                        _ => return Err("reply requires int, byte, a float type, []byte, bool, string, error, tuple or void".into())
                    };
                    let outcome = vm.resume(seq, result)?;
                    finish(
                        &mut vm, outcome, &demo, manual, &mut out, &mut input, providers,
                    )?;
                }
                "reject" => {
                    if !demo_enabled || !manual {
                        return Err("enable host manual first".into());
                    }
                    vm.reject(
                        rest.trim()
                            .parse::<u64>()
                            .map_err(|_| "expected request sequence")?,
                    )?;
                }
                "pending" => {
                    writeln!(out, "pending: {:?}", vm.pending_requests()).map_err(io_error)?
                }
                "tick" => {
                    let ms = rest
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| "expected milliseconds")?;
                    vm.advance_time(ms)?;
                    for _ in 0..256 {
                        let Some(result) = vm.poll()? else {
                            break;
                        };
                        finish(
                            &mut vm, result, &demo, manual, &mut out, &mut input, providers,
                        )?;
                        update(&mut vm)?;
                    }
                }
                "exports" => {
                    for f in module.functions.iter().filter(|f| f.exported) {
                        writeln!(out, "{} {} {:?}", f.id, f.name, f.signature).map_err(io_error)?;
                    }
                }
                "call" => {
                    let (name, args) = split_word(rest);
                    invoke(
                        &mut vm, &module, name, args, &demo, manual, &mut out, &mut input,
                        providers,
                    )?;
                }
                _ => return Err("unknown command; use help".into()),
            }
            Ok(())
        })();
        if let Err(e) = result {
            writeln!(out, "error: {e}").map_err(io_error)?;
        }
        update(&mut vm)?;
        poll_console(&mut vm, &demo, manual, &mut out, &mut input, providers)?;
    }
    if virtual_root {
        vm.unmount()?;
        update(&mut vm)?;
        providers.prune_calls(&vm)?;
    }
    Ok(())
}

/// Keep the interactive console's bounded command-boundary pumping policy.
fn poll_console(
    vm: &mut Vm,
    demo: &Registry,
    manual: bool,
    out: &mut impl Write,
    input: &mut impl BufRead,
    providers: &mut Providers,
) -> Result<()> {
    if let Err(e) = providers.prune_calls(vm) {
        writeln!(out, "error: {e}").map_err(io_error)?;
        return Ok(());
    }
    let mut remaining = 256;
    while remaining > 0 {
        if !vm.can_poll() {
            break;
        }
        if let Err(e) = providers.poll_events(vm) {
            writeln!(out, "error: {e}").map_err(io_error)?;
            break;
        }
        let mut progressed = false;
        for provider in [false, true] {
            if remaining == 0 || !vm.can_poll() {
                break;
            }
            let turn = if provider {
                providers.poll_requests(vm)
            } else {
                vm.poll()
            };
            match turn {
                Ok(Some(result)) => {
                    progressed = true;
                    remaining -= 1;
                    if let Err(e) = finish(vm, result, demo, manual, out, input, providers) {
                        writeln!(out, "error: {e}").map_err(io_error)?;
                    }
                    update(vm)?;
                }
                Ok(None) => {}
                Err(e) => {
                    writeln!(out, "error: {e}").map_err(io_error)?;
                    return Ok(());
                }
            }
        }
        if !progressed {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Tests typed console argument parsing, arity rejection and escaping of terminal control
    /// characters in displayed strings. Takes no parameters and returns `()`. Panics if an
    /// expected conversion, rejection or escaping assertion fails.
    #[test]
    fn typed_input_and_safe_text() {
        assert_eq!(
            values(&[Type::String], "Hallo Nexa").unwrap(),
            vec![Value::text("Hallo Nexa").unwrap()]
        );
        assert_eq!(
            values(&[Type::Int, Type::Bool], "42\ttrue").unwrap(),
            vec![Value::Int(42), Value::Bool(true)]
        );
        assert!(values(&[Type::Int], "true").is_err());
        assert!(values(&[], "unexpected").is_err());
        assert!(!display(&Value::text("\x1b[2J").unwrap()).contains('\x1b'));
    }

    #[test]
    fn native_drain_runs_unreferenced_stacks_across_yield_quantum_and_text() {
        let registry = contracts::parse(text_host::CONTRACT).unwrap();
        let print = Id::new(text_host::PRINT_LINE).unwrap();
        let worker = Id::symbol("vstack", "Worker");
        let entry = Id::symbol("fn", "Entry");
        let main = Id::symbol("fn", "Main");
        let function = |id, name: &str, exported, asynchronous, code| Function {
            id,
            name: name.into(),
            exported,
            asynchronous,
            owner: None,
            signature: Signature {
                args: vec![],
                result: None,
            },
            locals: vec![],
            code,
        };
        let module = Module {
            language: Language::PlusPlus,
            library: false,
            identity: None,
            library_version: None,
            dependency_versions: Default::default(),
            dependencies: vec![],
            function_exports: vec![],
            type_exports: vec![],
            type_imports: vec![],
            execution: execution::ExecutionDescriptors {
                vstacks: vec![execution::VStackDescriptor {
                    id: worker,
                    name: "Worker".into(),
                    version: SymbolVersion::INITIAL,
                    entry,
                    members: vec![execution::ContextMember {
                        target: entry,
                        visibility: execution::Visibility::Public,
                    }],
                }],
                ..Default::default()
            },
            hosts: vec![registry.function(print).unwrap().clone()],
            imports: vec![],
            states: vec![],
            ui: None,
            functions: vec![
                function(
                    main,
                    "Main",
                    true,
                    false,
                    vec![Op::VStackCreate(worker), Op::VStackStart, Op::Return],
                ),
                function(
                    entry,
                    "Entry",
                    false,
                    true,
                    vec![
                        Op::VStackYield,
                        Op::Const(Value::Int(0)),
                        Op::Pop,
                        Op::Const(Value::text("child").unwrap()),
                        Op::AwaitHost(print),
                        Op::Return,
                    ],
                ),
            ],
        };
        let bytes = binary::nxbf::encode_module(&module).unwrap();
        let program = linker::Program::link_with_registry(&bytes, &[], &registry).unwrap();
        let mut vm = Vm::new(
            program,
            vm::Limits {
                fuel: 3,
                ..Default::default()
            },
        )
        .unwrap();
        let mut input = io::Cursor::new(Vec::<u8>::new());
        let mut providers = Providers::default();
        let mut out = Vec::new();
        let turn = vm.start(main, &[]).unwrap();
        assert_eq!(
            finish_text(&mut vm, turn, &mut input, &mut out, &mut providers).unwrap(),
            Some(Execution::Completed(None))
        );
        assert!(out.is_empty());
        drain_text(&mut vm, false, true, &mut input, &mut out, &mut providers).unwrap();
        assert_eq!(out, b"child\n");
        assert!(vm.pending_requests().is_empty());
        assert!(vm.poll().unwrap().is_none());

        // The first stack exhausts its lifetime fuel before executing; the
        // independent second stack still reaches its text output. The host
        // reports the failure only after draining eligible work.
        let mut failing = module.clone();
        let main_fn = failing.functions.iter_mut().find(|f| f.id == main).unwrap();
        let receiver = Type::Reference(ReferenceType::VStack(DescriptorRef {
            module: None,
            name: "Worker".into(),
            version: SymbolVersion::INITIAL,
        }));
        main_fn.locals.push(receiver.clone());
        drop(main_fn.code.splice(
            0..0,
            [
                Op::VStackCreate(worker),
                Op::StoreLocal(0),
                Op::LoadLocal(0),
                Op::Const(Value::Int(-1)),
                Op::Const(Value::Int(0)),
                Op::VStackSetBudget,
                Op::LoadLocal(0),
                Op::VStackStart,
            ],
        ));
        let bytes = binary::nxbf::encode_module(&failing).unwrap();
        let mut vm = Vm::new(
            linker::Program::link_with_registry(&bytes, &[], &registry).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        assert_eq!(vm.start(main, &[]).unwrap(), Execution::Completed(None));
        let mut out = Vec::new();
        assert!(
            drain_text(&mut vm, false, true, &mut input, &mut out, &mut providers)
                .unwrap_err()
                .contains("virtual stack instruction budget exhausted")
        );
        assert_eq!(out, b"child\n");
        assert!(vm.poll().unwrap().is_none());

        // A direct asynchronous entry must not finish at its first join wait.
        let mut joining = module;
        let evaluate = Id::symbol("fn", "Evaluate");
        let mut evaluate_fn = function(
            evaluate,
            "Evaluate",
            true,
            true,
            vec![
                Op::VStackCreate(worker),
                Op::StoreLocal(0),
                Op::LoadLocal(0),
                Op::VStackStart,
                Op::LoadLocal(0),
                Op::VStackJoin,
                Op::Const(Value::Int(42)),
                Op::Return,
            ],
        );
        evaluate_fn.signature.result = Some(Type::Int);
        evaluate_fn.locals.push(receiver);
        joining.functions.push(evaluate_fn);
        let bytes = binary::nxbf::encode_module(&joining).unwrap();
        let mut vm = Vm::new(
            linker::Program::link_with_registry(&bytes, &[], &registry).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        assert_eq!(vm.start(evaluate, &[]).unwrap(), Execution::AwaitingStack);
        let mut out = Vec::new();
        assert_eq!(
            drain_text(&mut vm, true, true, &mut input, &mut out, &mut providers).unwrap(),
            Some(Value::Int(42))
        );
        assert_eq!(out, b"child\n");
        assert!(vm.poll().unwrap().is_none());

        // The ordinary entry's join fails after the independent worker yields.
        // Its propagated failure must not prevent that worker's next turn.
        let evaluate_fn = joining
            .functions
            .iter_mut()
            .find(|f| f.id == evaluate)
            .unwrap();
        drop(
            evaluate_fn
                .code
                .splice(4..4, [Op::VStackCreate(worker), Op::VStackStart]),
        );
        drop(evaluate_fn.code.splice(
            2..2,
            [
                Op::LoadLocal(0),
                Op::Const(Value::Int(-1)),
                Op::Const(Value::Int(0)),
                Op::VStackSetBudget,
            ],
        ));
        let bytes = binary::nxbf::encode_module(&joining).unwrap();
        let mut vm = Vm::new(
            linker::Program::link_with_registry(&bytes, &[], &registry).unwrap(),
            vm::Limits::default(),
        )
        .unwrap();
        assert_eq!(vm.start(evaluate, &[]).unwrap(), Execution::AwaitingStack);
        let mut out = Vec::new();
        assert!(
            drain_text(&mut vm, true, true, &mut input, &mut out, &mut providers)
                .unwrap_err()
                .contains("virtual stack instruction budget exhausted")
        );
        assert_eq!(out, b"child\n");
        assert!(!vm.has_pending_stack_joins());
        assert!(vm.poll().unwrap().is_none());
    }

    /** `nxvm run` used to give up once the first instruction quantum was spent. */
    #[test]
    fn entry_runs_past_its_first_instruction_quantum() {
        let mut code = Vec::new();
        for _ in 0..100 {
            code.extend([Op::Const(Value::Int(0)), Op::Pop]);
        }
        code.push(Op::Return);
        let module = Module {
            language: Language::PlusPlus,
            library: false,
            identity: None,
            library_version: None,
            dependency_versions: Default::default(),
            dependencies: vec![],
            function_exports: vec![],
            type_exports: vec![],
            type_imports: vec![],
            execution: Default::default(),
            hosts: vec![],
            imports: vec![],
            states: vec![],
            ui: None,
            functions: vec![Function {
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
                code,
            }],
        };
        let bytes = binary::nxbf::encode_module(&module).unwrap();
        let program = linker::Program::link(&bytes, &[]).unwrap();
        let limits = vm::Limits {
            fuel: 3,
            ..Default::default()
        };
        let mut vm = Vm::new(program, limits).unwrap();
        let mut providers = Providers::default();
        invoke_text(&mut vm, &bytes, "Main", &[], &mut providers).unwrap();
    }

    #[test]
    fn long_input_preserves_following_commands() {
        let mut data = vec![b'x'; 8193];
        data.extend_from_slice(b"\nquit\n");
        let mut input = io::Cursor::new(data);
        let mut line = Vec::new();
        assert!(read_line(&mut input, &mut line).unwrap());
        assert_eq!(line.len(), 8194);
        assert!(read_line(&mut input, &mut line).unwrap());
        assert_eq!(line, b"quit\n");
        assert!(!read_line(&mut input, &mut line).unwrap());
    }
}
