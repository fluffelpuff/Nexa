//! Import-free guest ABI. Host writes input through bounded byte setters.
//! No raw pointer dereferencing, no app-controlled host imports.
//!
//! Each thread owns a session with staged inputs and a linked VM. The host
//! exchanges bounded byte payloads and numeric transport status codes.
use crate::{
    limits::with_load_budget,
    linker::Program,
    vm::{Execution, HostCapabilities, Limits, MemoryLimits, Vm},
    *,
};
use std::cell::RefCell;

/// Holds the staged binaries, transport buffers and runtime for one host session.
struct Session {
    input: Vec<u8>,
    output: Vec<u8>,
    app: Option<Vec<u8>>,
    libs: Vec<(String, Vec<u8>)>,
    registry: contracts::Registry,
    /// Host-selected logical byte budgets applied when constructing the VM.
    memory: MemoryLimits,
    shared_fuel: Option<u64>,
    shared_memory: Option<u64>,
    /// Logical bytes that reading and linking the staged binaries may use.
    load: Option<u64>,
    host: HostCapabilities,
    nsi_functions: Vec<(contracts::NsiFunction, String)>,
    nsi_events: Vec<(contracts::NsiEvent, String)>,
    host_events: Vec<(contracts::HostEvent, String)>,
    subscriptions: Vec<(u64, Value, vm::SystemEvent)>,
    last_subscription: u64,
    vm: Option<Vm>,
}

impl Session {
    /// Creates an empty `Session` with no application, libraries or VM. Returns `Self` with
    /// empty input and output buffers and a default host contract registry.
    fn new() -> Self {
        Self {
            input: vec![],
            output: vec![],
            app: None,
            libs: vec![],
            registry: contracts::Registry::default(),
            memory: MemoryLimits::default(),
            shared_fuel: None,
            shared_memory: None,
            load: None,
            host: HostCapabilities::default(),
            nsi_functions: vec![],
            nsi_events: vec![],
            host_events: vec![],
            subscriptions: vec![],
            last_subscription: 0,
            vm: None,
        }
    }
}

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session::new());
}

/// Runs `f` (`impl FnOnce(&mut Session) -> Result<Vec<u8>>`) against the thread-local session.
/// Returns `u32`: 0 on success and 1 on error. Replaces the output buffer with the returned
/// bytes or UTF-8 error text. May panic if the session is already borrowed; callbacks must not
/// reenter this ABI.
fn operation(f: impl FnOnce(&mut Session) -> Result<Vec<u8>>) -> u32 {
    operation_with_output_limit(u32::MAX as usize, f)
}

fn operation_with_output_limit(max: usize, f: impl FnOnce(&mut Session) -> Result<Vec<u8>>) -> u32 {
    let status = SESSION.with(|cell| {
        let mut s = cell.borrow_mut();
        // Keep ABI transport status separate from the encoded guest execution outcome.
        match f(&mut s) {
            Ok(out) if out.len() <= max => {
                s.output = out;
                0
            }
            Ok(_) => {
                s.output = b"ABI output limit".to_vec();
                1
            }
            Err(e) => {
                s.output = e.into_bytes();
                1
            }
        }
    });
    trusted_entropy::clear();
    status
}
// Consumed host payloads are not retained until a later input or reset.

/// Runs `f` (`impl FnOnce(&mut Session) -> Result<Vec<u8>>`) through `operation`. Returns the
/// same `u32` status and replaces the output buffer. Releases the input buffer after either
/// success or a returned error, preventing reuse of a consumed payload.
fn consume_input(f: impl FnOnce(&mut Session) -> Result<Vec<u8>>) -> u32 {
    consume_input_with_limit(None, f)
}

fn consume_input_with_limit(
    limit: Option<usize>,
    f: impl FnOnce(&mut Session) -> Result<Vec<u8>>,
) -> u32 {
    operation(|s| {
        let result = if limit.is_some_and(|max| s.input.len() > max) {
            Err("input limit".into())
        } else {
            f(s)
        };
        // Release consumed input even when the operation returns an error.
        s.input = Vec::new();
        result
    })
}
// These symbols form the trusted host ABI; the language cannot call them.

/// Resets the current thread-local ABI session. Returns `()` and discards all staged binaries,
/// contract registrations, buffers and VM state.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_reset() {
    trusted_entropy::clear();
    SESSION.with(|s| *s.borrow_mut() = Session::new());
}

/// Allocates a zero-filled host input buffer of `len` (`u32`) bytes. Returns `u32` status 0 on
/// success or 1 when allocation fails. Replaces the previous input and output
/// buffers; failed allocation leaves input empty and exposes an error message.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_input_size(len: u32) -> u32 {
    operation(|s| {
        s.input = Vec::new();
        s.input
            .try_reserve_exact(len as usize)
            .map_err(|_| "input allocation failed")?;
        s.input.resize(len as usize, 0);
        Ok(vec![])
    })
}

/// Writes `value` (`u32`, restricted to 0 through 255) at `index` (`u32`, zero-based byte
/// offset) in the allocated input buffer. Returns `u32` status 0 on success or 1 for an invalid
/// value or index. Leaves the output buffer unchanged.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_input_byte(index: u32, value: u32) -> u32 {
    SESSION.with(|cell| {
        let mut s = cell.borrow_mut();
        // Reject out-of-range values before narrowing them to a byte.
        if value > 255 {
            return 1;
        }
        match s.input.get_mut(index as usize) {
            Some(b) => {
                *b = value as u8;
                0
            }
            None => 1,
        }
    })
}

/// Supplies one word of a fresh 256-byte entropy batch, independently of guest input.
/// Only the trusted host calls this export; each ABI operation discards unused entropy.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_entropy_word(index: u32, word: u32) -> u32 {
    if trusted_entropy::word(index, word) {
        0
    } else {
        1
    }
}

/// Stages the application in session `s` (`&mut Session`) with optional required execution profile
/// `expected` (`Option<Language>`). Returns `Result<Vec<u8>>` with empty success bytes. Rejects
/// duplicate loads, invalid binaries, libraries and profile mismatches.
/// Transfers input ownership to the staged application on success.
fn load_app(s: &mut Session, expected: Option<Language>) -> Result<Vec<u8>> {
    if s.vm.is_some() || s.app.is_some() {
        return Err("app already loaded; reset first".into());
    }
    let m = binary::decode(&s.input)?;
    foreign::verify_wasm_target(&m)?;
    if m.library {
        return Err("expected app".into());
    }
    if expected.is_some_and(|p| p != m.language) {
        return Err("NXBF execution profile mismatch".into());
    }
    s.app = Some(std::mem::take(&mut s.input));
    Ok(vec![])
}

/// Stages an application binary from the input buffer without requiring a particular language
/// profile. Returns `u32` status 0 or 1; failures include duplicate loading and
/// invalid or non-application binaries. On success transfers the input to the staged
/// application; on failure retains it and writes error text.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_load_app() -> u32 {
    operation(|s| load_app(s, None))
}

/// Stages an application from the input buffer using required language `profile` (`u32`).
/// Returns `u32` status 0 on success or 1 for unsupported profile values, profile mismatches or
/// other loading errors. Transfers the input on success; on error writes a diagnostic and
/// retains the input.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_load_app_as(profile: u32) -> u32 {
    operation(|s| {
        load_app(
            s,
            Some(Language::from_byte(
                u8::try_from(profile).map_err(|_| "invalid language profile")?,
            )?),
        )
    })
}

/// Stages a library from the input buffer, encoded as a little-endian u64 alias length, UTF-8 alias and
/// binary payload. An alias length of zero takes the identity the library declares. Returns `u32`
/// status 0 or 1. Rejects invalid or duplicate aliases, malformed binaries, non-libraries,
/// mismatched declared identities and calls after linking.
/// Consumes the input on both outcomes.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_add_library() -> u32 {
    consume_input_with_limit(None, |s| {
        if s.vm.is_some() {
            return Err("already linked".into());
        }
        let (alias, bytes) = prefixed(&s.input).ok_or("invalid alias length")?;
        let n = alias.len();
        let alias = std::str::from_utf8(alias)
            .map_err(|_| "invalid alias utf8")?
            .to_owned();
        // Reject duplicate aliases to keep library resolution unambiguous.
        if n != 0 && (!valid_import_path(&alias) || s.libs.iter().any(|(a, _)| a == &alias)) {
            return Err("invalid/duplicate alias".into());
        }
        let module = binary::decode(bytes)?;
        foreign::verify_wasm_target(&module)?;
        if !module.library {
            return Err("expected library".into());
        }
        // Without an alias the library names itself; the same rules apply to that name.
        let alias = if n == 0 {
            let identity = module
                .identity
                .clone()
                .ok_or("library declares no identity")?;
            if !valid_import_path(&identity) || s.libs.iter().any(|(a, _)| a == &identity) {
                return Err("invalid/duplicate alias".into());
            }
            identity
        } else {
            alias
        };
        if module.identity.as_deref() != Some(alias.as_str()) {
            return Err(format!("invalid library identity: {alias}"));
        }
        drop(module);
        let mut binary = Vec::new();
        binary
            .try_reserve_exact(bytes.len())
            .map_err(|_| "library allocation failed")?;
        binary.extend_from_slice(bytes);
        s.libs.push((alias, binary));
        s.input = Vec::new();
        Ok(vec![])
    })
}

/// Sets two little-endian `u32` logical byte budgets from the host input buffer:
/// state and task, in that order (zero disables the corresponding cap).
/// Returns status 0 on success or 1 for invalid values or an already linked VM.
/// The trusted host may configure budgets only before linking; input is consumed.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_set_memory_limits() -> u32 {
    consume_input(|s| {
        if s.vm.is_some() || s.input.len() != 8 {
            return Err("invalid memory limit configuration".into());
        }
        let mut values = [0usize; 2];
        for (i, chunk) in s.input.chunks_exact(4).enumerate() {
            values[i] =
                u32::from_le_bytes(chunk.try_into().map_err(|_| "memory limit encoding")?) as usize;
        }
        let memory = MemoryLimits {
            state: if values[0] == 0 {
                usize::MAX
            } else {
                values[0]
            },
            task: if values[1] == 0 {
                usize::MAX
            } else {
                values[1]
            },
        };
        memory.validate()?;
        s.memory = memory;
        Ok(vec![])
    })
}

/// Sets optional VM-wide fuel and logical memory caps and the load budget for reading
/// and linking the staged binaries, before linking only.
/// Each field is a presence byte followed by a little-endian u64. An absent
/// field must have a zero payload; a present zero is a real zero allowance.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_set_shared_budgets() -> u32 {
    consume_input(|s| {
        if s.vm.is_some() || s.input.len() != 27 {
            return Err("invalid shared budget configuration".into());
        }
        fn decode(field: &[u8]) -> Result<Option<u64>> {
            let value = u64::from_le_bytes(
                field[1..]
                    .try_into()
                    .map_err(|_| "shared budget encoding")?,
            );
            match field[0] {
                0 if value == 0 => Ok(None),
                1 => Ok(Some(value)),
                _ => Err("invalid shared budget field".into()),
            }
        }
        let fuel = decode(&s.input[..9])?;
        let memory = decode(&s.input[9..18])?;
        let load = decode(&s.input[18..])?;
        s.shared_fuel = fuel;
        s.shared_memory = memory;
        s.load = load;
        Ok(vec![])
    })
}

/// Trusted host capability bits: 1 text input, 2 text output, 4 UI,
/// 8 verified source metadata for the entire linked program. Set before linking.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_set_host_capabilities(flags: u32) -> u32 {
    operation(|s| {
        if s.vm.is_some() || flags & !15 != 0 {
            return Err("invalid host capabilities or already linked".into());
        }
        s.host = HostCapabilities {
            text_input_enabled: flags & 1 != 0,
            text_output_enabled: flags & 2 != 0,
            ui_enabled: flags & 4 != 0,
            trusted_source_metadata: flags & 8 != 0,
        };
        Ok(vec![])
    })
}

/// Links staged application and libraries with the registered host contracts. Parameters:
/// `fuel` (`u32`), instruction quantum. Returns `u32`
/// status 0 on success or 1 for missing application, repeated linking, link errors or invalid
/// VM limits. On success installs the VM and clears staged binaries, input and contract
/// registry.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_link(fuel: u32) -> u32 {
    operation(|s| {
        if s.vm.is_some() {
            return Err("already linked".into());
        }
        let app = s.app.as_ref().ok_or("app missing")?;
        let p = with_load_budget(s.load, || {
            Program::link_with_registry(app, &s.libs, &s.registry)
        })?;
        for op in p.system_instructions() {
            if let Op::SubscribeNSI(e, _) = op {
                if !s.nsi_events.iter().any(|(c, _)| c == e) {
                    return Err("WASM NSI event unavailable".into());
                }
            }
        }
        let mut vm = Vm::new_with_capabilities(
            p,
            Limits {
                fuel,
                memory: s.memory,
            },
            s.host,
        )?;
        vm.set_nsi_providers(
            s.nsi_functions
                .iter()
                .map(|(contract, _)| contract.clone())
                .collect(),
        )?;
        vm.set_shared_memory_budget(s.shared_memory)?;
        vm.set_shared_fuel_budget(s.shared_fuel);
        vm.set_arguments("web://", &[])?;
        s.vm = Some(vm);
        // Release staged inputs only after linking and VM initialization succeed.
        s.app = None;
        s.libs.clear();
        s.input = Vec::new();
        s.registry = contracts::Registry::default();
        Ok(vec![])
    })
}

/// Invokes an exported application entry using a 16-byte little-endian function ID followed by
/// encoded arguments in the input buffer. Returns `u32` status 0 or 1. Writes the encoded
/// execution result or an error; rejects invalid input, an unlinked VM and invocation failures.
/// Consumes the input and may start or suspend guest execution.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_invoke() -> u32 {
    consume_input(|s| {
        let id = Id::new(u128::from_le_bytes(
            s.input
                .get(..16)
                .ok_or("missing entry ID")?
                .try_into()
                .map_err(|_| "entry ID")?,
        ))?;
        let args = read_values(&s.input[16..])?;
        let vm = s.vm.as_mut().ok_or("not linked")?;
        let result = vm.start(id, &args)?;
        encode_execution(&s.nsi_functions, result)
    })
}

/// Returns the current output buffer length as `u32` bytes without modifying the session.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_output_size() -> u32 {
    SESSION.with(|s| s.borrow().output.len() as u32)
}

/// Reads the output byte at zero-based `index` (`u32`). Returns `u32` in 0 through 255 for a
/// valid byte, or the sentinel 256 when the index is outside the buffer. Does not mutate the
/// session.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_output_byte(index: u32) -> u32 {
    SESSION.with(|s| {
        s.borrow()
            .output
            .get(index as usize)
            .map_or(256, |&b| b as u32)
    })
}

/// Decodes consecutive ABI values from `bytes` (`&[u8]`). Returns `Result<Vec<Value>>`;
/// propagates malformed data and value validation errors from the binary decoder.
fn read_values(bytes: &[u8]) -> Result<Vec<Value>> {
    binary::read_values(bytes)
}

/// Serializes execution outcome `e` (`Execution`) into `Vec<u8>`. Tag 0 denotes completion with
/// an optional encoded value; tag 1 denotes a host request followed by its little-endian
/// sequence, function ID and encoded arguments. Tag 3 is a quantum pause,
/// and tag 4 is a committed ordinary join wait; neither has a payload.
/// Tag 5 denotes an NSI request with sequence, manifest row and typed arguments.
fn encode_execution(
    functions: &[(contracts::NsiFunction, String)],
    e: Execution,
) -> Result<Vec<u8>> {
    Ok(match e {
        Execution::Paused => vec![3],
        Execution::AwaitingStack => vec![4],
        Execution::Completed(v) => {
            let mut b = vec![0];
            if let Some(v) = v {
                ui::put_value(&mut b, &v);
            }
            b
        }
        Execution::AwaitingHost(r) => {
            let mut b = vec![1];
            b.extend(r.sequence.to_le_bytes());
            b.extend(r.function.bytes());
            for v in r.args {
                ui::put_value(&mut b, &v);
            }
            b
        }
        Execution::AwaitingNSI(request) => {
            let row = &functions
                .iter()
                .find(|(f, _)| f == &request.function)
                .ok_or("WASM NSI function unavailable")?
                .1;
            let mut out = vec![5];
            out.extend(request.sequence.to_le_bytes());
            put_nsi_row(&mut out, row)?;
            for v in request.args {
                ui::put_value(&mut out, &v);
            }
            out
        }
    })
}

/// Parses the UTF-8 contract document in the input buffer and replaces the staged host registry
/// on success. Returns `u32` status 0 or 1 for success or invalid UTF-8, contract validation
/// failure, or an already linked VM. Consumes the input on both outcomes.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_register_contract() -> u32 {
    consume_input_with_limit(None, |s| {
        if s.vm.is_some() {
            return Err("already linked".into());
        }
        s.registry = embedded::parse_declarations(
            std::str::from_utf8(&s.input).map_err(|_| "contract utf8")?,
        )?;
        Ok(vec![])
    })
}

/// Register external host handlers after linking. Input is a sequence of
/// little-endian 128-bit IDs of existing host function contracts.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_register_host_handlers() -> u32 {
    consume_input(|s| {
        if s.input.len() % 16 != 0 {
            return Err("invalid host handler IDs".into());
        }
        let ids = s
            .input
            .chunks_exact(16)
            .map(|bytes| {
                Id::new(u128::from_le_bytes(
                    bytes.try_into().map_err(|_| "invalid host handler ID")?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        s.vm.as_mut()
            .ok_or("not linked")?
            .register_external_host_handlers(&ids)?;
        Ok(vec![])
    })
}

/// Tighten the linked VM profile. Input is a newline-separated list of names.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_disable_features() -> u32 {
    consume_input_with_limit(Some(nexa::limits::WASM_FEATURE_INPUT_GUARD), |s| {
        let text = std::str::from_utf8(&s.input).map_err(|_| "feature profile utf8")?;
        let names = if text.is_empty() {
            vec![]
        } else {
            text.split('\n').map(str::to_owned).collect::<Vec<_>>()
        };
        s.vm.as_mut()
            .ok_or("not linked")?
            .disable_features(&names)?;
        Ok(vec![])
    })
}

/// Splits input that begins with a little-endian `u64` length into the bytes of that
/// length and the rest.
fn prefixed(input: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = input.split_first_chunk::<8>()?;
    rest.split_at_checked(usize::try_from(u64::from_le_bytes(*length)).ok()?)
}

/// Splits input into strings, each a `u64` little-endian byte length and UTF-8 bytes.
fn strings(mut input: &[u8]) -> Result<Vec<String>> {
    let mut out = vec![];
    while !input.is_empty() {
        let (text, rest) = prefixed(input).ok_or("invalid string list")?;
        out.push(
            std::str::from_utf8(text)
                .map_err(|_| "string list utf8")?
                .to_owned(),
        );
        input = rest;
    }
    Ok(out)
}

/// Sets the program arguments of the linked VM: the program name, then the arguments.
/// Input is a string list. Fails once the program has read its arguments.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_set_arguments() -> u32 {
    consume_input(|s| {
        let list = strings(&s.input)?;
        let (program, arguments) = list.split_first().ok_or("missing program name")?;
        s.vm.as_mut()
            .ok_or("not linked")?
            .set_arguments(program, arguments)?;
        Ok(vec![])
    })
}

/// Replaces the environment variables of the linked VM. Input is a string list of
/// alternating names and values. Fails once the program has used its environment.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_set_environment() -> u32 {
    consume_input(|s| {
        let list = strings(&s.input)?;
        if list.len() % 2 != 0 {
            return Err("environment variable without a value".into());
        }
        let variables = nexa::launch::Environment::new(list.chunks(2).map(|v| (&v[0], &v[1])))?;
        s.vm.as_mut()
            .ok_or("not linked")?
            .set_environment(Some(variables))?;
        Ok(vec![])
    })
}

/// Configure an instance-local filesystem mount or tighten its access mode.
/// The trusted SDK owns provider callbacks; only routing metadata crosses this ABI.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_fs_configure() -> u32 {
    consume_input(|s| {
        #[cfg(feature = "without-fs")]
        {
            let _ = s;
            Err("filesystem disabled by build profile".into())
        }
        #[cfg(not(feature = "without-fs"))]
        {
            let text = std::str::from_utf8(&s.input).map_err(|_| "filesystem config utf8")?;
            let fields: Vec<_> = text.split('\n').collect();
            let vm = s.vm.as_mut().ok_or("not linked")?;
            match fields.as_slice() {
                ["mode", mode] => vm.set_fs_mode(crate::filesystem::FsMode::parse(mode)?)?,
                ["share", path, kind, rights, token, mask] => {
                    let file = match *kind {
                        "file" => true,
                        "dir" => false,
                        _ => return Err("invalid filesystem mount kind".into()),
                    };
                    let writable = match *rights {
                        "ro" => false,
                        "rw" => true,
                        _ => return Err("invalid filesystem mount rights".into()),
                    };
                    vm.share_external_filesystem(
                        path,
                        writable,
                        file,
                        token.parse().map_err(|_| "invalid filesystem token")?,
                        mask.parse().map_err(|_| "invalid filesystem operations")?,
                    )?;
                }
                ["resources", path] => vm.share_resources(path)?,
                ["memory", path, rights] => vm.share_memory(
                    path,
                    match *rights {
                        "ro" => false,
                        "rw" => true,
                        _ => return Err("invalid filesystem mount rights".into()),
                    },
                )?,
                ["unshare", path, kind] => vm.unshare_filesystem(
                    path,
                    match *kind {
                        "file" => true,
                        "dir" => false,
                        _ => return Err("invalid filesystem mount kind".into()),
                    },
                )?,
                _ => return Err("invalid filesystem configuration".into()),
            }
            Ok(vec![])
        }
    })
}

/// Configure the instance's trusted network provider and target permissions.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_network_configure() -> u32 {
    consume_input(|s| {
        let text = std::str::from_utf8(&s.input).map_err(|_| "network config utf8")?;
        let fields: Vec<_> = text.split('\n').collect();
        let vm = s.vm.as_mut().ok_or("not linked")?;
        match fields.as_slice() {
            ["mode", mode] => vm.set_network_mode(crate::network::NetworkMode::parse(mode)?)?,
            ["get-mode"] => return Ok(vm.network_mode().name().as_bytes().to_vec()),
            ["allow", target] => vm.allow_connection(target)?,
            ["revoke", target] => vm.revoke_connection(target)?,
            ["clear"] => vm.clear_network_permissions()?,
            ["list"] => return Ok(vm.list_network_permissions().join("\n").into_bytes()),
            ["udp-live"] => {
                return Ok(vm
                    .live_udp_connections()
                    .iter()
                    .map(|(token, _)| token.to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into_bytes())
            }
            ["webrtc-live"] => {
                return Ok(vm
                    .live_webrtc_connections()
                    .iter()
                    .map(|(token, _)| token.to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into_bytes())
            }
            ["ssh-live"] => {
                return Ok(vm
                    .live_ssh_connections()
                    .iter()
                    .map(|(token, _)| token.to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into_bytes())
            }
            ["websocket-live"] => {
                return Ok(vm
                    .live_websocket_connections()
                    .iter()
                    .map(|(token, _)| token.to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into_bytes())
            }
            ["tls-live"] => {
                return Ok(vm
                    .live_tls_connections()
                    .iter()
                    .map(|(token, _)| token.to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into_bytes())
            }
            ["tcp-live"] => {
                return Ok(vm
                    .live_tcp_connections()
                    .iter()
                    .map(|(token, _)| token.to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into_bytes())
            }
            ["provider", id, modes] => {
                let id = crate::Id::new(id.parse().map_err(|_| "invalid network function ID")?)?;
                let op = crate::network_contract::NetOp::from_id(id)
                    .ok_or("unknown network function")?;
                vm.register_network_provider(
                    op,
                    modes
                        .parse()
                        .map_err(|_| "invalid network provider modes")?,
                )?;
            }
            _ => return Err("invalid network configuration".into()),
        }
        Ok(vec![])
    })
}

/// Share raw bytes as one VM-owned file. Header: rights byte, u64 path length, UTF-8 path.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_fs_share_file() -> u32 {
    consume_input(|s| {
        #[cfg(feature = "without-fs")]
        {
            let _ = s;
            Err("filesystem disabled by build profile".into())
        }
        #[cfg(not(feature = "without-fs"))]
        {
            let (writable, rest) = match s.input.split_first() {
                Some((rights @ (0 | 1), rest)) => (*rights == 1, rest),
                _ => return Err("invalid filesystem file header".into()),
            };
            let (path, data) = prefixed(rest).ok_or("invalid filesystem file path")?;
            let path = std::str::from_utf8(path).map_err(|_| "filesystem path utf8")?;
            let data = data.to_vec();
            s.vm.as_mut()
                .ok_or("not linked")?
                .share_file(path, data, writable)?;
            Ok(vec![])
        }
    })
}

// Stage only provider declarations. The separate host contract document supplies grants.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_register_nsi() -> u32 {
    consume_input(|s| {
        if s.vm.is_some() {
            return Err("already linked".into());
        }
        let text = std::str::from_utf8(&s.input).map_err(|_| "NSI manifest utf8")?;
        let mut functions = Vec::new();
        let mut events = Vec::new();
        let mut host_events = Vec::new();
        for row in text
            .lines()
            .map(str::trim)
            .filter(|r| !r.is_empty() && !r.starts_with('#'))
        {
            let kind = row.split_whitespace().next().unwrap_or("");
            if !matches!(kind, "nsi-function" | "nsi-event" | "host-event") {
                return Err("invalid NSI provider declaration".into());
            }
            let parsed = contracts::parse(row)?;
            if let Some(f) = parsed.nsi_functions().next() {
                if functions.iter().any(|(c, _)| c == f) {
                    return Err("duplicate WASM NSI function".into());
                }
                functions.push((f.clone(), row.to_owned()));
            } else if let Some(e) = parsed.nsi_events().next() {
                if events.iter().any(|(c, _)| c == e) {
                    return Err("duplicate WASM NSI event".into());
                }
                events.push((e.clone(), row.to_owned()));
            } else if let Some(e) = parsed.host_events().next() {
                let e = &contracts::derived_event(e);
                if host_events
                    .iter()
                    .any(|(c, _): &(contracts::HostEvent, String)| c.id == e.id)
                {
                    return Err("duplicate WASM host event provider".into());
                }
                host_events.push((e.clone(), row.to_owned()));
            } else {
                return Err("empty NSI declaration".into());
            };
        }
        // Validate the combined declarations, including signature conflicts.
        contracts::parse(text)?;
        s.nsi_functions = functions;
        s.nsi_events = events;
        s.host_events = host_events;
        Ok(vec![])
    })
}

fn put_nsi_row(out: &mut Vec<u8>, row: &str) -> Result<()> {
    out.extend(
        u32::try_from(row.len())
            .map_err(|_| "NSI row too long")?
            .to_le_bytes(),
    );
    out.extend(row.as_bytes());
    Ok(())
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_resume_nsi() -> u32 {
    consume_input(|s| {
        let sequence = u64::from_le_bytes(
            s.input
                .get(..8)
                .ok_or("missing NSI sequence")?
                .try_into()
                .map_err(|_| "NSI sequence")?,
        );
        let args =
            s.vm.as_ref()
                .ok_or("not linked")?
                .read_provider_values(sequence, &s.input[8..])?;
        if args.len() > 1 {
            return Err("expected at most one NSI result".into());
        }
        let result =
            s.vm.as_mut()
                .ok_or("not linked")?
                .resume_nsi(sequence, args.into_iter().next())?;
        encode_execution(&s.nsi_functions, result)
    })
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_reject_nsi() -> u32 {
    consume_input(|s| {
        let sequence = u64::from_le_bytes(
            s.input
                .as_slice()
                .try_into()
                .map_err(|_| "expected NSI sequence")?,
        );
        s.vm.as_mut().ok_or("not linked")?.reject_nsi(sequence)?;
        Ok(vec![])
    })
}

// Transport tokens refer to committed VM handles. Live execution references never cross the ABI.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_nsi_subscriptions() -> u32 {
    operation(|s| {
        let vm = s.vm.as_ref().ok_or("not linked")?;
        let committed: Vec<_> = vm
            .system_subscriptions()
            .map(|(h, e)| (h.clone(), e.clone()))
            .collect();
        s.subscriptions
            .retain(|(_, h, e)| committed.iter().any(|(ch, ce)| ch == h && ce == e));
        for (h, e) in committed {
            if s.subscriptions
                .iter()
                .any(|(_, ch, ce)| ch == &h && ce == &e)
            {
                continue;
            }
            s.last_subscription = s
                .last_subscription
                .checked_add(1)
                .ok_or("NSI subscription sequence exhausted")?;
            s.subscriptions.push((s.last_subscription, h, e));
        }
        let mut out = vec![u8::from(vm.can_poll())];
        for (token, _, event) in &s.subscriptions {
            // A host event without a provider module is emitted by the embedder
            // through `nexa_host_event`; there is nothing to subscribe to.
            if let vm::SystemEvent::Host(contract) = event {
                if !s.host_events.iter().any(|(e, _)| e == contract) {
                    continue;
                }
            }
            let row = match event {
                vm::SystemEvent::Nsi(contract) => s
                    .nsi_events
                    .iter()
                    .find(|(e, _)| e == contract)
                    .map(|(_, row)| row),
                vm::SystemEvent::Host(contract) => s
                    .host_events
                    .iter()
                    .find(|(e, _)| e == contract)
                    .map(|(_, row)| row),
            }
            .ok_or("WASM system event provider unavailable")?;
            out.extend(token.to_le_bytes());
            put_nsi_row(&mut out, row)?;
        }
        Ok(out)
    })
}

/// Delivers a host event the program declares to its subscriptions; the handlers
/// run at the next poll. Input: little-endian `u64` name length, the UTF-8 name
/// `alias::name`, then the encoded arguments. Writes the number of subscriptions
/// that received it as a little-endian `u32`.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_host_event() -> u32 {
    consume_input(|s| {
        let (name, args) = prefixed(&s.input).ok_or("name")?;
        let name = std::str::from_utf8(name).map_err(|_| "event name utf8")?;
        let args = read_values(args)?;
        let count =
            s.vm.as_mut()
                .ok_or("not linked")?
                .emit_host_event(name, &args)?;
        Ok(u32::try_from(count)
            .map_err(|_| "subscription count exceeds wire format")?
            .to_le_bytes()
            .to_vec())
    })
}

#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_nsi_event_enqueue() -> u32 {
    consume_input(|s| {
        let token = u64::from_le_bytes(
            s.input
                .get(..8)
                .ok_or("missing NSI subscription")?
                .try_into()
                .map_err(|_| "NSI subscription")?,
        );
        let args = read_values(&s.input[8..])?;
        let (_, handle, event) = s
            .subscriptions
            .iter()
            .find(|(t, _, _)| *t == token)
            .ok_or("stale NSI subscription")?;
        s.vm.as_mut()
            .ok_or("not linked")?
            .enqueue_system_event(handle, event, &args)?;
        Ok(vec![])
    })
}

/// Resumes a pending host request from an eight-byte little-endian sequence and at most one
/// encoded result value. Returns `u32` status 0 or 1 and writes the next encoded execution
/// outcome or error text. Rejects malformed payloads, extra results, missing VM and invalid
/// resumptions; consumes the input.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_resume() -> u32 {
    consume_input(|s| {
        let seq = u64::from_le_bytes(
            s.input
                .get(..8)
                .ok_or("missing request sequence")?
                .try_into()
                .map_err(|_| "sequence")?,
        );
        let args =
            s.vm.as_ref()
                .ok_or("not linked")?
                .read_provider_values(seq, &s.input[8..])?;
        // The host response protocol permits at most one result value.
        if args.len() > 1 {
            return Err("expected at most one result".into());
        }
        let vm = s.vm.as_mut().ok_or("not linked")?;
        let result = vm.resume(seq, args.into_iter().next())?;
        encode_execution(&s.nsi_functions, result)
    })
}

/// Rejects a pending host request identified by the eight-byte little-endian sequence in the
/// input buffer. Returns `u32` status 0 or 1 for invalid payload, missing VM or stale request.
/// Cancels the corresponding task through the VM and consumes the input.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_reject() -> u32 {
    consume_input(|s| {
        let seq = u64::from_le_bytes(
            s.input
                .as_slice()
                .try_into()
                .map_err(|_| "expected request sequence")?,
        );
        s.vm.as_mut().ok_or("not linked")?.reject(seq)?;
        Ok(vec![])
    })
}

/// Returns the numeric ABI version code as `u32` without changing the session or output buffer.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_abi_version() -> u32 {
    crate::ABI_VERSION_CODE
}

/// Exact source pairing for the ABI.
///
/// Writes the embedded source-pairing fingerprint as UTF-8 bytes without trailing whitespace to
/// the output buffer. Returns `u32` status 0. Does not require a linked VM.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_abi_fingerprint() -> u32 {
    operation(|_| {
        Ok(include_str!("../../../ABI-FINGERPRINT")
            .trim_end()
            .as_bytes()
            .to_vec())
    })
}

/// Writes the declarations of the staged application and libraries to the output
/// buffer, so the host binding can see which functions, components and events it has
/// to provide. Returns `u32` status 0, or 1 if a staged module cannot be read.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_requirements() -> u32 {
    operation(|s| {
        let app = s.app.as_ref().ok_or("app missing")?;
        let required = with_load_budget(s.load, || Program::requirements(app, &s.libs))?;
        Ok(contracts::write(&required).into_bytes())
    })
}

/// Writes the execution profile (derived from NXBF UI presence) as a single byte, preferring the linked VM and otherwise
/// decoding the staged application. Returns `u32` status 0 or 1 if neither application nor VM
/// is available or decoding fails.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_language() -> u32 {
    operation(|s| {
        let language = if let Some(vm) = &s.vm {
            vm.language()
        } else {
            binary::decode(s.app.as_ref().ok_or("app missing")?)?.language
        };
        Ok(vec![language as u8])
    })
}

/// Mounts the main guest view in the linked VM. Returns `u32` status 0 or 1 for an unlinked VM
/// or rejected mount operation. May run mount hooks and generate UI patches; replaces the
/// output buffer with empty bytes or a diagnostic.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_ui_mount() -> u32 {
    operation(|s| {
        s.vm.as_mut().ok_or("not linked")?.mount()?;
        Ok(vec![])
    })
}

/// Unmounts the main view through the VM. Returns `u32` status 0 or 1 for missing VM or
/// lifecycle errors. May cancel work, run unmount hooks and enqueue removal patches.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_ui_unmount() -> u32 {
    operation(|s| {
        s.vm.as_mut().ok_or("not linked")?.unmount()?;
        Ok(vec![])
    })
}

/// Drains pending UI patches from the linked VM and writes the encoded patch batch to the
/// output buffer. Returns `u32` status 0 on success or 1 when no VM is linked. Reading patches
/// consumes the pending batch.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_ui_take() -> u32 {
    operation(|s| {
        Ok(ui::encode_batch(
            &s.vm.as_mut().ok_or("not linked")?.take_patches(),
        ))
    })
}

/// Dispatches a UI event from the input buffer: little-endian generation (`u64`), node (`u64`),
/// event ID (`u128`) and encoded arguments. Returns `u32` status 0 or 1 and writes the encoded
/// execution outcome or error. Rejects malformed input, missing VM and invalid event routes;
/// consumes the payload and may execute guest code.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_ui_dispatch() -> u32 {
    consume_input(|s| {
        let b = &s.input;
        let generation = u64::from_le_bytes(
            b.get(..8)
                .ok_or("generation")?
                .try_into()
                .map_err(|_| "generation")?,
        );
        let node = u64::from_le_bytes(b.get(8..16).ok_or("node")?.try_into().map_err(|_| "node")?);
        let event = Id::new(u128::from_le_bytes(
            b.get(16..32)
                .ok_or("event")?
                .try_into()
                .map_err(|_| "event")?,
        ))?;
        let args = read_values(&b[32..])?;
        let vm = s.vm.as_mut().ok_or("not linked")?;
        let result = vm.dispatch(generation, node, event, &args)?;
        encode_execution(&s.nsi_functions, result)
    })
}

/// Suspends the main view through the linked VM. Returns `u32` status 0 or 1 for missing VM or
/// lifecycle errors. Updates view lifecycle state and may generate UI patches.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_ui_suspend() -> u32 {
    operation(|s| {
        s.vm.as_mut().ok_or("not linked")?.suspend_view()?;
        Ok(vec![])
    })
}

/// Resumes the suspended main view through the linked VM. Returns `u32` status 0 or 1 for
/// missing VM or lifecycle errors. Updates view lifecycle state and may generate UI patches.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_ui_resume() -> u32 {
    operation(|s| {
        s.vm.as_mut().ok_or("not linked")?.resume_view()?;
        Ok(vec![])
    })
}

/// Advances the guest scheduler by `milliseconds` (`u32`) of host-supplied elapsed time.
/// Returns `u32` status 0 or 1 for missing VM or clock/lifecycle errors. May make timer jobs
/// eligible for execution; a suspended view does not advance through this operation.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_clock_advance(milliseconds: u32) -> u32 {
    operation(|s| {
        s.vm.as_mut()
            .ok_or("not linked")?
            .advance_time(milliseconds)?;
        Ok(vec![])
    })
}

/// Queues a UI event from the input buffer: little-endian generation (`u64`), node (`u64`),
/// event ID (`u128`) and encoded arguments. Returns `u32` status 0 or 1. Rejects malformed
/// payloads, missing VM, invalid routes or scheduler errors; consumes the input and queues work
/// without directly dispatching it.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_event_enqueue() -> u32 {
    consume_input(|s| {
        let b = &s.input;
        let generation = u64::from_le_bytes(
            b.get(..8)
                .ok_or("generation")?
                .try_into()
                .map_err(|_| "generation")?,
        );
        let node = u64::from_le_bytes(b.get(8..16).ok_or("node")?.try_into().map_err(|_| "node")?);
        let event = Id::new(u128::from_le_bytes(
            b.get(16..32)
                .ok_or("event")?
                .try_into()
                .map_err(|_| "event")?,
        ))?;
        let args = read_values(&b[32..])?;
        s.vm.as_mut()
            .ok_or("not linked")?
            .enqueue_event(generation, node, event, &args)?;
        Ok(vec![])
    })
}

/// Polls the linked VM for eligible work. Returns `u32` status 0 or 1; writes the encoded
/// execution outcome, the single-byte idle tag 2, or an error diagnostic. May execute a queued
/// guest task and produce host requests or UI updates.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_poll() -> u32 {
    operation(|s| {
        let vm = s.vm.as_mut().ok_or("not linked")?;
        match vm.poll()? {
            Some(result) => encode_execution(&s.nsi_functions, result),
            None => Ok(vec![2]),
        }
    })
}

/// Writes pending host request sequences as a little-endian `u64` count followed by
/// little-endian `u64` identifiers. Returns `u32` status 0 or 1 when no VM is linked. Does not
/// consume pending requests.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_pending_requests() -> u32 {
    operation(|s| {
        let ids = s.vm.as_ref().ok_or("not linked")?.pending_requests();
        // Prefix the request identifiers with their count for host-side decoding.
        let mut out = (ids.len() as u64).to_le_bytes().to_vec();
        for id in ids {
            out.extend(id.to_le_bytes());
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_compiler::compiler;

    /// Copies test payload `bytes` (`&[u8]`) into the ABI input buffer. Returns `()`; panics if
    /// allocation or any byte write fails. Replaces the session input through the public host
    /// interface.
    fn input(bytes: &[u8]) {
        assert_eq!(nexa_input_size(bytes.len() as u32), 0);
        for (i, b) in bytes.iter().enumerate() {
            assert_eq!(nexa_input_byte(i as u32, *b as u32), 0);
        }
    }

    /// Reads the current ABI output through the byte-access functions. Returns a copied
    /// `Vec<u8>` without consuming the output buffer.
    fn output() -> Vec<u8> {
        (0..nexa_output_size())
            .map(|i| nexa_output_byte(i) as u8)
            .collect()
    }

    #[cfg(all(feature = "vmscript", not(target_arch = "wasm32")))]
    #[test]
    fn wasm_loader_rejects_verified_native_foreign_binary() {
        let source = concat!(
            "#scriptrun python Calc\n\t#export fn Next() int;\n",
            "\tdef Next(): return 42\n#end\nfn Main() {}\n"
        );
        let compiled = compiler::compile_with_foreign_bindings(
            &[source],
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            &[],
            &[],
            &[],
        )
        .unwrap();
        let mut module = compiled.module;
        module.execution.foreign_bindings = compiled.bindings;
        let bytes = binary::nxbf::encode_module(&module).unwrap();
        assert!(binary::decode(&bytes).is_ok());
        nexa_reset();
        input(&bytes);
        assert_eq!(nexa_load_app(), 1);
        assert!(String::from_utf8(output())
            .unwrap()
            .contains("WebAssembly target"));
        input(&bytes);
        assert_eq!(nexa_load_app_as(Language::PlusPlus as u32), 1);
        assert!(String::from_utf8(output())
            .unwrap()
            .contains("WebAssembly target"));
        nexa_reset();
    }

    #[cfg(all(feature = "vmscript", not(target_arch = "wasm32")))]
    #[test]
    fn wasm_loader_rejects_nxbf_foreign_library() {
        let source = concat!(
            "#scriptrun python Calc\n\t#export fn Next() int;\n",
            "\tdef Next(): return 42\n#end\nexport fn Run() int {\n\treturn Calc::Next();\n}\n"
        );
        let module = compiler::compile_named_for_language(
            &[source],
            true,
            Some("demo/foreign"),
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
        )
        .unwrap();
        let bytes = binary::nxbf::encode_module(&module).unwrap();
        assert!(binary::nxbf::decode(&bytes)
            .unwrap()
            .sections
            .contains_key(binary::nxbf::FOREIGN));
        nexa_reset();
        let alias = b"demo/foreign";
        let mut payload = (alias.len() as u64).to_le_bytes().to_vec();
        payload.extend_from_slice(alias);
        payload.extend_from_slice(&bytes);
        input(&payload);
        assert_eq!(nexa_add_library(), 1);
        assert!(String::from_utf8(output())
            .unwrap()
            .contains("WebAssembly target"));
        assert_eq!(nexa_input_byte(0, 0), 1);
        SESSION.with(|s| assert!(s.borrow().libs.is_empty()));
        nexa_reset();
    }

    #[test]
    fn external_host_handlers_are_visible_to_symbolic_feature_queries() {
        let source = r#"fn Main() {}
export fn ModuleReady() bool {
	return vm_feature_available("test/feature");
}
export fn FunctionReady() bool {
	return vm_feature_available("test/feature", "Ready");
}
"#;
        let manifest = "function 61423 test/feature Ready - -";
        let registry = contracts::parse(manifest).unwrap();
        let module = compiler::compile_named_for_language(
            &[source],
            false,
            None,
            &[],
            &registry,
            Language::PlusPlus,
        )
        .unwrap();
        let bytes = binary::nxbf::encode_module(&module).unwrap();
        let module_query = module
            .functions
            .iter()
            .find(|f| f.name == "ModuleReady")
            .unwrap()
            .id;
        let function_query = module
            .functions
            .iter()
            .find(|f| f.name == "FunctionReady")
            .unwrap()
            .id;
        let ready = Id::new(61423).unwrap();
        nexa_reset();
        input(manifest.as_bytes());
        assert_eq!(nexa_register_contract(), 0);
        input(&bytes);
        assert_eq!(nexa_load_app_as(Language::PlusPlus as u32), 0);
        assert_eq!(nexa_link(1000), 0);
        let query = |entry: Id, expected: bool| {
            input(&entry.bytes());
            assert_eq!(nexa_invoke(), 0);
            let result = output();
            assert_eq!(result[0], 0);
            assert_eq!(
                binary::read_values(&result[1..]).unwrap(),
                vec![Value::Bool(expected)]
            );
        };
        query(module_query, false);
        query(function_query, false);
        // A batch with an unknown contract must not publish even its valid IDs.
        let mut invalid = ready.bytes().to_vec();
        invalid.extend(Id::new(61424).unwrap().bytes());
        input(&invalid);
        assert_eq!(nexa_register_host_handlers(), 1);
        query(module_query, false);
        input(&[1]);
        assert_eq!(nexa_register_host_handlers(), 1);
        input(&ready.bytes());
        assert_eq!(nexa_register_host_handlers(), 0);
        input(&ready.bytes());
        assert_eq!(nexa_register_host_handlers(), 0);
        query(module_query, true);
        query(function_query, true);
        nexa_reset();
    }

    #[test]
    fn wasm_host_can_tighten_vm_feature_profile() {
        let source = "fn Main() {}\nexport fn Available() bool {\n\treturn vm_feature_available(\"await\");\n}\n";
        let module = compiler::compile_named_for_language(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
        )
        .unwrap();
        let entry = module
            .functions
            .iter()
            .find(|f| f.name == "Available")
            .unwrap()
            .id;
        nexa_reset();
        input(&binary::nxbf::encode_module(&module).unwrap());
        assert_eq!(nexa_load_app_as(Language::PlusPlus as u32), 0);
        assert_eq!(nexa_link(1000), 0);
        let query = |expected| {
            input(&entry.bytes());
            assert_eq!(nexa_invoke(), 0);
            let result = output();
            assert_eq!(result[0], 0);
            assert_eq!(
                binary::read_values(&result[1..]).unwrap(),
                vec![Value::Bool(expected)]
            );
        };
        query(true);
        input(b"await\nloop.unknown");
        assert_eq!(nexa_disable_features(), 1);
        query(true);
        input(b"await");
        assert_eq!(nexa_disable_features(), 0);
        input(b"");
        assert_eq!(nexa_disable_features(), 0);
        query(false);
        nexa_reset();
    }

    #[test]
    fn nsi_checks_wasm_provider_catalog() {
        let source = r#"#registry
	0x0001:0x0002 Echo@1.0 (int) -> int = NSI_ECHO
#end
fn Main() {}
export fn Evaluate() int {
	if nsi_fn_available(NSI_ECHO) {
		return NSI_ECHO(42);
	}
	return 0;
}
export fn Unchecked() int {
	return NSI_ECHO(42);
}
"#;
        let module = compiler::compile_named_for_language(
            &[source],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
        )
        .unwrap();
        let bytes = binary::nxbf::encode_module(&module).unwrap();
        let entry = module
            .functions
            .iter()
            .find(|f| f.name == "Evaluate")
            .unwrap()
            .id;
        let unchecked = module
            .functions
            .iter()
            .find(|f| f.name == "Unchecked")
            .unwrap()
            .id;
        let manifest = "nsi-function 0x0001 0x0002 Echo 1.0 sync int int";
        let policy =
            format!("{manifest}\ngrant-nsi-function @app 0x0001 0x0002 Echo 1.0 sync int int");
        for (present, granted) in [(false, false), (false, true), (true, false), (true, true)] {
            nexa_reset();
            input(if granted {
                policy.as_bytes()
            } else if present {
                manifest.as_bytes()
            } else {
                b""
            });
            assert_eq!(nexa_register_contract(), 0);
            if present {
                input(manifest.as_bytes());
                assert_eq!(nexa_register_nsi(), 0);
            }
            input(&bytes);
            assert_eq!(nexa_load_app_as(Language::PlusPlus as u32), 0);
            assert_eq!(nexa_link(1000), 0);
            input(&entry.bytes());
            assert_eq!(nexa_invoke(), 0);
            let result = output();
            if present && granted {
                assert_eq!(result[0], 5);
                let mut response = result[1..9].to_vec();
                binary::append_value(&mut response, &Value::Int(42));
                input(&response);
                assert_eq!(nexa_resume_nsi(), 0);
                assert_eq!(
                    binary::read_values(&output()[1..]).unwrap(),
                    vec![Value::Int(42)]
                );
            } else {
                assert_eq!(result[0], 0);
                assert_eq!(
                    binary::read_values(&result[1..]).unwrap(),
                    vec![Value::Int(0)]
                );
                input(&unchecked.bytes());
                assert_eq!(nexa_invoke(), 1);
                // The message is followed by an NXBC trace.
                let expected: &[u8] = if present {
                    b"NSI function not granted to module"
                } else {
                    b"NSI function unavailable"
                };
                assert!(output().starts_with(expected));
            }
        }
        nexa_reset();
    }

    #[test]
    fn nsi_wire_keeps_provider_definitions_grants_and_channels_separate() {
        nexa_reset();
        const ECHO: &str = "nsi-function 0x0001 0x0002 Echo 1.0 sync int int";
        const LATER: &str = "nsi-function 0x0001 0x0002 Later 1.0 async int int";
        const READY: &str = "nsi-event 0x0001 0x0002 Ready 1.0 int";
        const HOST_READY: &str = "host-event 90001 demo Ready int";
        let manifest = [ECHO, LATER, READY, HOST_READY].join("\n");
        let registry = contracts::parse(&manifest).unwrap();
        let echo = registry
            .nsi_functions()
            .find(|f| f.symbol.name == "Echo")
            .unwrap()
            .clone();
        let later = registry
            .nsi_functions()
            .find(|f| f.symbol.name == "Later")
            .unwrap()
            .clone();
        let event = registry.nsi_events().next().unwrap().clone();
        let host_event = registry
            .host_events()
            .find(|e| e.alias == "demo" && e.name == "Ready")
            .map(contracts::derived_event)
            .unwrap();
        let handler = Id::symbol("fn", "Handle");
        let function =
            |name: &str, exported, asynchronous, args: Vec<Type>, result, code| Function {
                id: Id::symbol("fn", name),
                name: name.into(),
                exported,
                asynchronous,
                owner: None,
                locals: args.clone(),
                signature: Signature { args, result },
                code,
            };
        let module = Module {
            jit: false,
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
            ui: None,
            states: vec![
                State {
                    name: "sub".into(),
                    initial: Value::NullReference(ReferenceType::NsiSubscription),
                    storage: Storage::State,
                },
                State {
                    name: "count".into(),
                    initial: Value::Int(0),
                    storage: Storage::State,
                },
                State {
                    name: "hostsub".into(),
                    initial: Value::NullReference(ReferenceType::HostSubscription),
                    storage: Storage::State,
                },
            ],
            functions: vec![
                function("Main", true, false, vec![], None, vec![Op::Return]),
                function(
                    "Sync",
                    true,
                    false,
                    vec![],
                    Some(Type::Int),
                    vec![Op::Const(Value::Int(17)), Op::CallNSI(echo), Op::Return],
                ),
                function(
                    "Async",
                    true,
                    true,
                    vec![],
                    Some(Type::Int),
                    vec![Op::Const(Value::Int(19)), Op::AwaitNSI(later), Op::Return],
                ),
                function(
                    "Listen",
                    true,
                    false,
                    vec![],
                    None,
                    vec![
                        Op::SubscribeNSI(event, handler),
                        Op::StoreState(0),
                        Op::Return,
                    ],
                ),
                function(
                    "Current",
                    true,
                    false,
                    vec![],
                    Some(Type::Int),
                    vec![Op::LoadState(1), Op::Return],
                ),
                function(
                    "Handle",
                    false,
                    false,
                    vec![Type::Int],
                    None,
                    vec![
                        Op::LoadLocal(0),
                        Op::StoreState(1),
                        Op::LoadState(0),
                        Op::UnsubscribeNSI,
                        Op::Return,
                    ],
                ),
                function(
                    "ListenHost",
                    true,
                    false,
                    vec![],
                    None,
                    vec![
                        Op::SubscribeHost(host_event, Id::symbol("fn", "HandleHost")),
                        Op::StoreState(2),
                        Op::Return,
                    ],
                ),
                function(
                    "HandleHost",
                    false,
                    false,
                    vec![Type::Int],
                    None,
                    vec![
                        Op::LoadLocal(0),
                        Op::StoreState(1),
                        Op::LoadState(2),
                        Op::UnsubscribeHost,
                        Op::Return,
                    ],
                ),
            ],
        };
        let grants = "grant-nsi-function @app 0x0001 0x0002 Echo 1.0 sync int int\ngrant-nsi-function @app 0x0001 0x0002 Later 1.0 async int int\ngrant-nsi-event @app 0x0001 0x0002 Ready 1.0 int\ngrant-host-event @app demo::Ready";
        // The host's own declarations name the event; only the provider numbers it.
        let declared = manifest.replace(HOST_READY, "host-event - demo Ready int");
        let policy = format!("{declared}\n{grants}");
        input(policy.as_bytes());
        assert_eq!(nexa_register_nsi(), 1); // Provider input cannot grant rights.
        input(manifest.as_bytes());
        assert_eq!(nexa_register_nsi(), 0);
        input(declared.as_bytes());
        assert_eq!(nexa_register_contract(), 0);
        input(&binary::nxbf::encode_module(&module).unwrap());
        assert_eq!(nexa_load_app_as(Language::PlusPlus as u32), 0);
        assert_eq!(nexa_link(1000), 1); // Missing module grants.
        input(policy.as_bytes());
        assert_eq!(nexa_register_contract(), 0);
        input(b"");
        assert_eq!(nexa_register_nsi(), 0);
        assert_eq!(nexa_link(1000), 1); // No actual provider declarations.
        input(manifest.as_bytes());
        assert_eq!(nexa_register_nsi(), 0);
        assert_eq!(nexa_link(1000), 0);
        for (name, row, value) in [("Sync", ECHO, 17), ("Async", LATER, 19)] {
            input(&Id::symbol("fn", name).bytes());
            assert_eq!(nexa_invoke(), 0);
            let request = output();
            assert_eq!(request[0], 5);
            let sequence = &request[1..9];
            let length = u32::from_le_bytes(request[9..13].try_into().unwrap()) as usize;
            assert_eq!(&request[13..13 + length], row.as_bytes());
            assert_eq!(
                binary::read_values(&request[13 + length..]).unwrap(),
                vec![Value::Int(value)]
            );
            let mut response = sequence.to_vec();
            binary::append_value(&mut response, &Value::Int(value));
            input(&response);
            assert_eq!(nexa_resume(), 1); // Cannot answer NSI over ordinary host channel.
            input(&response);
            assert_eq!(nexa_resume_nsi(), 0);
            assert_eq!(
                binary::read_values(&output()[1..]).unwrap(),
                vec![Value::Int(value)]
            );
            input(&response);
            assert_eq!(nexa_resume_nsi(), 1); // Replayed response.
        }
        input(&Id::symbol("fn", "Listen").bytes());
        assert_eq!(nexa_invoke(), 0);
        assert_eq!(nexa_nsi_subscriptions(), 0);
        let sub = output();
        assert_eq!(sub[0], 1);
        let token = &sub[1..9];
        let length = u32::from_le_bytes(sub[9..13].try_into().unwrap()) as usize;
        assert_eq!(&sub[13..13 + length], READY.as_bytes());
        let mut delivery = token.to_vec();
        binary::append_value(&mut delivery, &Value::Bool(true));
        input(&delivery);
        assert_eq!(nexa_nsi_event_enqueue(), 1); // Wrong event payload type.
        delivery.truncate(8);
        binary::append_value(&mut delivery, &Value::Int(42));
        input(&delivery);
        assert_eq!(nexa_nsi_event_enqueue(), 0);
        assert_eq!(nexa_poll(), 0);
        assert_eq!(nexa_nsi_subscriptions(), 0);
        assert_eq!(output(), vec![1]); // Handler unsubscribed itself.
        input(&delivery);
        assert_eq!(nexa_nsi_event_enqueue(), 1);
        input(&Id::symbol("fn", "Current").bytes());
        assert_eq!(nexa_invoke(), 0);
        assert_eq!(
            binary::read_values(&output()[1..]).unwrap(),
            vec![Value::Int(42)]
        );
        input(&Id::symbol("fn", "ListenHost").bytes());
        assert_eq!(nexa_invoke(), 0);
        assert_eq!(nexa_nsi_subscriptions(), 0);
        let host_sub = output();
        assert_ne!(&host_sub[1..9], token);
        assert_eq!(&host_sub[13..], HOST_READY.as_bytes());
        let mut host_delivery = host_sub[1..9].to_vec();
        binary::append_value(&mut host_delivery, &Value::Bool(true));
        input(&host_delivery);
        assert_eq!(nexa_nsi_event_enqueue(), 1);
        host_delivery.truncate(8);
        binary::append_value(&mut host_delivery, &Value::Int(43));
        input(&host_delivery);
        assert_eq!(nexa_nsi_event_enqueue(), 0);
        assert_eq!(nexa_poll(), 0);
        assert_eq!(nexa_nsi_subscriptions(), 0);
        assert_eq!(output(), vec![1]);
        input(&host_delivery);
        assert_eq!(nexa_nsi_event_enqueue(), 1);
        input(&Id::symbol("fn", "Current").bytes());
        assert_eq!(nexa_invoke(), 0);
        assert_eq!(
            binary::read_values(&output()[1..]).unwrap(),
            vec![Value::Int(43)]
        );
        nexa_reset();
    }

    /// Tests that successful and failed contract registration release their input, and that
    /// replacement clears the buffer. On 32-bit targets also checks failed allocation.
    /// Returns `()`; assertion failures panic.
    /// Resets and modifies the test session.
    #[test]
    fn consumed_input_is_released_and_cannot_be_replayed() {
        nexa_reset();
        input(b"function 1 demo Echo int int");
        assert_eq!(nexa_register_contract(), 0);
        assert_eq!(nexa_input_byte(0, 0), 1);
        input(b"invalid contract");
        assert_eq!(nexa_register_contract(), 1);
        assert_eq!(nexa_input_byte(0, 0), 1);
        input(b"x");
        assert_eq!(nexa_input_size(0), 0);
        assert_eq!(nexa_input_byte(0, 0), 1);
        // u32::MAX exceeds Vec's isize::MAX capacity on 32-bit targets only.
        // Do not request a real 4 GiB allocation in a native 64-bit test.
        #[cfg(target_pointer_width = "32")]
        {
            input(b"x");
            assert_eq!(nexa_input_size(u32::MAX), 1);
            assert_eq!(nexa_input_byte(0, 0), 1);
        }
        nexa_reset();
    }

    #[test]
    fn virtual_stack_work_uses_existing_poll_and_resume_protocol() {
        nexa_reset();
        let registry = contracts::parse(text_host::CONTRACT).unwrap();
        let print = Id::new(text_host::PRINT_LINE).unwrap();
        let mut module = compiler::compile_named_for_language(
            &["@use text \"text\"\nfn Main() {}\nfn Entry() {\n\ttext::PrintLine(\"child\");\n}\n"],
            false, None, &[], &registry, Language::PlusPlus,
        ).unwrap();
        let entry = module
            .functions
            .iter()
            .find(|f| f.name == "Entry")
            .unwrap()
            .id;
        let main = module
            .functions
            .iter()
            .find(|f| f.name == "Main")
            .unwrap()
            .id;
        let worker = Id::symbol("vstack", "Worker");
        module.execution.vstacks.push(execution::VStackDescriptor {
            id: worker,
            name: "Worker".into(),
            version: SymbolVersion::INITIAL,
            entry,
            members: vec![execution::ContextMember {
                target: entry,
                visibility: execution::Visibility::Public,
            }],
        });
        for f in &mut module.functions {
            if f.id == main {
                f.code = vec![Op::VStackCreate(worker), Op::VStackStart, Op::Return];
            } else if f.id == entry {
                f.asynchronous = true;
                f.code = vec![
                    Op::VStackYield,
                    Op::Const(Value::Int(0)),
                    Op::Pop,
                    Op::Const(Value::text("child").unwrap()),
                    Op::AwaitHost(print),
                    Op::Return,
                ];
            }
        }
        input(text_host::CONTRACT.as_bytes());
        assert_eq!(nexa_register_contract(), 0);
        input(&binary::nxbf::encode_module(&module).unwrap());
        assert_eq!(nexa_load_app_as(Language::PlusPlus as u32), 0);
        assert_eq!(nexa_link(3), 0);
        input(&main.bytes());
        assert_eq!(nexa_invoke(), 0);
        assert_eq!(output(), vec![0]); // Entry ended, child is ready.
        assert_eq!(nexa_poll(), 0);
        assert_eq!(output(), vec![0]); // Explicit yield committed.
        assert_eq!(nexa_poll(), 0);
        assert_eq!(output(), vec![3]); // Exclusive quantum pause.
        input(&0u64.to_le_bytes());
        assert_eq!(nexa_resume(), 0);
        let request = output();
        assert_eq!(request[0], 1);
        let sequence = u64::from_le_bytes(request[1..9].try_into().unwrap());
        assert_eq!(&request[9..25], &print.bytes());
        assert_eq!(
            binary::read_values(&request[25..]).unwrap(),
            vec![Value::text("child").unwrap()]
        );
        assert_eq!(nexa_pending_requests(), 0);
        let mut pending = 1u64.to_le_bytes().to_vec();
        pending.extend(sequence.to_le_bytes());
        assert_eq!(output(), pending);
        input(&sequence.to_le_bytes());
        assert_eq!(nexa_resume(), 0);
        assert_eq!(output(), vec![0]);
        assert_eq!(nexa_poll(), 0);
        assert_eq!(output(), vec![2]);
        assert_eq!(nexa_pending_requests(), 0);
        assert_eq!(output(), vec![0; 8]);
        nexa_reset();
    }

    #[test]
    fn ordinary_join_has_distinct_pending_abi_status() {
        nexa_reset();
        let registry = contracts::parse("").unwrap();
        let mut module = compiler::compile_named_for_language(
            &["fn Main() {}\nfn Entry() {}\nexport fn Evaluate() int {\n\treturn 42;\n}\n"],
            false,
            None,
            &[],
            &registry,
            Language::PlusPlus,
        )
        .unwrap();
        let entry = module
            .functions
            .iter()
            .find(|f| f.name == "Entry")
            .unwrap()
            .id;
        let evaluate = module
            .functions
            .iter()
            .find(|f| f.name == "Evaluate")
            .unwrap()
            .id;
        let worker = Id::symbol("vstack", "Worker");
        module.execution.vstacks.push(execution::VStackDescriptor {
            id: worker,
            name: "Worker".into(),
            version: SymbolVersion::INITIAL,
            entry,
            members: vec![execution::ContextMember {
                target: entry,
                visibility: execution::Visibility::Public,
            }],
        });
        let f = module
            .functions
            .iter_mut()
            .find(|f| f.id == evaluate)
            .unwrap();
        f.asynchronous = true;
        f.locals = vec![Type::Reference(ReferenceType::VStack(DescriptorRef {
            module: None,
            name: "Worker".into(),
            version: SymbolVersion::INITIAL,
        }))];
        f.code = vec![
            Op::VStackCreate(worker),
            Op::StoreLocal(0),
            Op::LoadLocal(0),
            Op::VStackStart,
            Op::LoadLocal(0),
            Op::VStackJoin,
            Op::Const(Value::Int(42)),
            Op::Return,
        ];
        input(&binary::nxbf::encode_module(&module).unwrap());
        assert_eq!(nexa_load_app_as(Language::PlusPlus as u32), 0);
        assert_eq!(nexa_link(100), 0);
        input(&evaluate.bytes());
        assert_eq!(nexa_invoke(), 0);
        assert_eq!(output(), vec![4]);
        assert_eq!(nexa_poll(), 0);
        assert_eq!(output(), vec![0]);
        assert_eq!(nexa_poll(), 0);
        let mut expected = vec![0];
        ui::put_value(&mut expected, &Value::Int(42));
        assert_eq!(output(), expected);
        assert_eq!(nexa_poll(), 0);
        assert_eq!(output(), vec![2]);
        nexa_reset();
    }

    #[test]
    fn host_shared_budget_configuration_and_link() {
        nexa_reset();
        let mut config = [0u8; 27];
        config[0] = 1; // Explicit zero fuel is distinct from unlimited.
        config[9] = 1;
        config[10..18].copy_from_slice(&u64::MAX.to_le_bytes());
        input(&config);
        assert_eq!(nexa_set_shared_budgets(), 0);
        assert_eq!(nexa_input_byte(0, 0), 1);
        config[9] = 0; // Noncanonical absent field.
        input(&config);
        assert_eq!(nexa_set_shared_budgets(), 1);
        input(&config[..26]);
        assert_eq!(nexa_set_shared_budgets(), 1);
        SESSION.with(|s| {
            let s = s.borrow();
            assert_eq!(s.shared_fuel, Some(0));
            assert_eq!(s.shared_memory, Some(u64::MAX));
        });
        let module = compiler::compile_named_for_language(
            &["fn Main() {}\nexport fn Answer() int {\n\treturn 42;\n}\n"],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
        )
        .unwrap();
        input(&binary::nxbf::encode_module(&module).unwrap());
        assert_eq!(nexa_load_app_as(Language::PlusPlus as u32), 0);
        assert_eq!(nexa_link(100000), 0);
        SESSION.with(|s| {
            let s = s.borrow();
            let vm = s.vm.as_ref().unwrap();
            assert_eq!(vm.shared_fuel_remaining(), Some(0));
            assert_eq!(vm.shared_memory_budget(), Some(u64::MAX));
        });
        input(&[0; 27]);
        assert_eq!(nexa_set_shared_budgets(), 1);
        input(&Id::symbol("function", "Answer").bytes());
        assert_eq!(nexa_invoke(), 1);
        assert!(String::from_utf8(output())
            .unwrap()
            .contains("shared instruction budget exhausted"));
        nexa_reset();
        SESSION.with(|s| {
            let s = s.borrow();
            assert_eq!(s.shared_fuel, None);
            assert_eq!(s.shared_memory, None);
        });
    }

    #[test]
    fn shared_memory_rejects_initial_state_before_installing_vm() {
        nexa_reset();
        let module = compiler::compile_named_for_language(
            &["state int n = 2;\nfn Main() {}\nexport fn Answer() int {\n\treturn n;\n}\n"],
            false,
            None,
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
        )
        .unwrap();
        input(&binary::nxbf::encode_module(&module).unwrap());
        assert_eq!(nexa_load_app_as(Language::PlusPlus as u32), 0);
        let mut config = [0u8; 27];
        config[9] = 1;
        input(&config);
        assert_eq!(nexa_set_shared_budgets(), 0);
        assert_eq!(nexa_link(100000), 1);
        assert!(String::from_utf8(output())
            .unwrap()
            .contains("shared logical memory budget exceeded"));
        SESSION.with(|s| {
            let s = s.borrow();
            assert!(s.vm.is_none());
            assert!(s.app.is_some());
        });
        input(&[0; 27]);
        assert_eq!(nexa_set_shared_budgets(), 0);
        assert_eq!(nexa_link(100000), 0);
        nexa_reset();
    }

    #[test]
    fn explicitly_supplied_versioned_library() {
        let registry = contracts::Registry::default();
        let mut library = compiler::compile_named_for_language(
            &["export fn Answer() int {\n\treturn 42;\n}\n"],
            true,
            Some("math"),
            &[],
            &registry,
            Language::PlusPlus,
        )
        .unwrap();
        let original = binary::nxbf::encode_module(&library).unwrap();
        let app = compiler::compile_named_for_language(
            &["@use math \"math\"\nfn Main() {}\nexport fn Evaluate() int {\n\treturn math::Answer();\n}\n"],
            false, None, &[("math".into(), original.clone())], &registry, Language::PlusPlus,
        ).unwrap();
        let app = binary::nxbf::encode_module(&app).unwrap();
        let stage = |identity: &str, bytes: &[u8]| {
            let mut payload = (identity.len() as u64).to_le_bytes().to_vec();
            payload.extend_from_slice(identity.as_bytes());
            payload.extend_from_slice(bytes);
            input(&payload);
            let status = nexa_add_library();
            assert_eq!(nexa_input_byte(0, 0), 1);
            status
        };
        let load = || {
            nexa_reset();
            input(&app);
            assert_eq!(nexa_load_app_as(Language::PlusPlus as u32), 0);
        };
        load();
        assert_eq!(nexa_link(100000), 1);
        assert!(String::from_utf8(output())
            .unwrap()
            .contains("missing library: math"));
        assert_eq!(stage("wrong", &original), 1);
        assert!(String::from_utf8(output())
            .unwrap()
            .contains("invalid library identity"));
        assert_eq!(stage("math", &original), 0);
        // The same library again, with and without a name, is a duplicate.
        assert_eq!(stage("math", &original), 1);
        assert_eq!(stage("", &original), 1);
        assert!(String::from_utf8(output())
            .unwrap()
            .contains("invalid/duplicate alias"));
        // Without a name the library is staged under the identity it declares.
        load();
        assert_eq!(stage("", &original), 0);
        assert_eq!(nexa_link(100000), 0);
        input(&Id::symbol("function", "Evaluate").bytes());
        assert_eq!(nexa_invoke(), 0);
        let mut expected = vec![0, 1];
        expected.extend_from_slice(&42i64.to_le_bytes());
        assert_eq!(output(), expected);
        library.library_version = Some("2.0.0".parse().unwrap());
        load();
        assert_eq!(
            stage("math", &binary::nxbf::encode_module(&library).unwrap()),
            0
        );
        assert_eq!(nexa_link(100000), 1);
        assert!(String::from_utf8(output())
            .unwrap()
            .contains("library version mismatch: math"));
        library.library_version = Some("1.1.0".parse().unwrap());
        library.function_exports[0].version = SymbolVersion { major: 2, minor: 0 };
        load();
        assert_eq!(
            stage("math", &binary::nxbf::encode_module(&library).unwrap()),
            0
        );
        assert_eq!(nexa_link(100000), 1);
        assert!(String::from_utf8(output())
            .unwrap()
            .contains("math.Answer@1.0"));
        nexa_reset();
    }

    /// Exercises the host ABI natively, covering version and fingerprint pairing, contract
    /// registration, linking, UI mounting, event dispatch, patch retrieval, unmounting and
    /// rejection of stale event generations. Returns `()`; setup or assertion failures panic.
    /// Resets and mutates the test session.
    #[test]
    fn native_exercise_of_wasm_abi_ui_path() {
        nexa_reset();
        assert_eq!(nexa_abi_version(), 0x00010000);
        assert_eq!(crate::ABI_VERSION, "1.0.0");
        assert_eq!(nexa_abi_fingerprint(), 0);
        assert_eq!(
            output(),
            include_str!("../../../ABI-FINGERPRINT")
                .trim_end()
                .as_bytes()
        );
        let contract = include_str!("../../../tests/fixtures/ui.rows");
        let r = contracts::parse(contract).unwrap();
        let m = compiler::compile_with_registry(
            &[include_str!("../../../tests/fixtures/ui.nxsh")],
            false,
            &[],
            &r,
        )
        .unwrap();
        let binary = binary::nxbf::encode_module(&m).unwrap();
        input(contract.as_bytes());
        assert_eq!(nexa_register_contract(), 0);
        input(&binary);
        assert_eq!(nexa_load_app(), 0);
        assert_eq!(nexa_set_host_capabilities(7), 0);
        assert_eq!(nexa_link(100_000), 0);
        assert_eq!(nexa_ui_mount(), 0);
        assert_eq!(nexa_ui_take(), 0);
        let initial = output();
        assert_eq!(&initial[..8], &1u64.to_le_bytes());
        assert_eq!(initial[16], 1);
        let mut event = 1u64.to_le_bytes().to_vec();
        event.extend(3u64.to_le_bytes());
        event.extend(contracts::component_event_id("button", "click").bytes());
        input(&event);
        assert_eq!(nexa_ui_dispatch(), 0);
        assert_eq!(output(), vec![0]);
        assert_eq!(nexa_ui_take(), 0);
        let update = output();
        assert_eq!(&update[8..16], &2u64.to_le_bytes());
        assert_eq!(update[16], 2);
        assert_eq!(nexa_ui_unmount(), 0);
        assert_eq!(nexa_ui_take(), 0);
        assert_eq!(output()[16], 0);
        input(&event);
        assert_eq!(nexa_ui_dispatch(), 1);
        assert_eq!(nexa_ui_mount(), 0);
        assert_eq!(nexa_ui_take(), 0);
        assert_eq!(&output()[..8], &2u64.to_le_bytes());
        input(&event);
        assert_eq!(nexa_ui_dispatch(), 1);
        nexa_reset();
    }

    /// Tests native ABI timer boundaries, polling, suspend/resume behavior, pending requests
    /// and rejection of time advancement after unmounting. Returns `()`; setup and assertion
    /// failures panic. Resets and mutates the test session.
    #[test]
    fn native_exercise_of_clock_and_lifecycle_abi() {
        nexa_reset();
        let contract = include_str!("../../../tests/fixtures/ui.rows");
        let r = contracts::parse(contract).unwrap();
        let source = "component Main() {\n\tstate int n = 0;\n\ton mount {\n\t\tn++;\n\t}\n\ttimer every 1000 {\n\t\tn++;\n\t}\n\tviewnml {\n\t\t<text>{n}</text>\n\t}\n}\n";
        let m = compiler::compile_with_registry(&[source], false, &[], &r).unwrap();
        let bytes = binary::nxbf::encode_module(&m).unwrap();
        input(contract.as_bytes());
        assert_eq!(nexa_register_contract(), 0);
        input(&bytes);
        assert_eq!(nexa_load_app(), 0);
        assert_eq!(nexa_set_host_capabilities(7), 0);
        assert_eq!(nexa_link(100_000), 0);
        assert_eq!(nexa_ui_mount(), 0);
        assert_eq!(nexa_ui_take(), 0);
        assert_eq!(nexa_clock_advance(999), 0);
        assert_eq!(nexa_poll(), 0);
        assert_eq!(output(), vec![2]);
        assert_eq!(nexa_clock_advance(1), 0);
        assert_eq!(nexa_poll(), 0);
        assert_eq!(output(), vec![0]);
        assert_eq!(nexa_ui_take(), 0);
        assert_eq!(output()[16], 2);
        assert_eq!(nexa_ui_suspend(), 0);
        assert_eq!(nexa_ui_take(), 0);
        assert_eq!(nexa_clock_advance(5000), 0);
        assert_eq!(nexa_poll(), 0);
        assert_eq!(output(), vec![2]);
        assert_eq!(nexa_ui_resume(), 0);
        assert_eq!(nexa_ui_take(), 0);
        assert_eq!(nexa_pending_requests(), 0);
        assert_eq!(output(), vec![0; 8]);
        assert_eq!(nexa_ui_unmount(), 0);
        assert_eq!(nexa_ui_take(), 0);
        assert_eq!(nexa_clock_advance(1000), 1);
        nexa_reset();
    }

    /// Tests guest invocation and binary result encoding for integer, interface, float and
    /// byte-slice values. Returns `()`; setup and assertion failures panic. Resets and mutates
    /// the test session.
    #[test]
    fn language_values_through_guest_abi() {
        nexa_reset();
        let contract = include_str!("../../../tests/fixtures/logic.rows");
        let r = contracts::parse(contract).unwrap();
        let m = compiler::compile_with_registry(
            &[include_str!("../../../tests/fixtures/language.nxsh")],
            false,
            &[],
            &r,
        )
        .unwrap();
        let bytes = binary::nxbf::encode_module(&m).unwrap();
        input(contract.as_bytes());
        assert_eq!(nexa_register_contract(), 0);
        input(&bytes);
        assert_eq!(nexa_load_app(), 0);
        assert_eq!(nexa_link(100_000), 0);
        for (name, value) in [
            ("Evaluate", Value::Int(42)),
            ("Interface", Value::Int(42)),
            ("Float", Value::float(4.0).unwrap()),
            (
                "Bytes",
                Value::make(
                    Type::Slice(std::sync::Arc::new(Type::Byte)),
                    vec![Value::Byte(0), Value::Byte(42), Value::Byte(255)],
                )
                .unwrap(),
            ),
        ] {
            input(&Id::symbol("function", name).bytes());
            assert_eq!(nexa_invoke(), 0);
            let mut expected = vec![0];
            binary::append_value(&mut expected, &value);
            assert_eq!(output(), expected);
        }
        nexa_reset();
    }
}

/// Four bytes: provider (0/1), focused, visible, screen_locked (0 unknown, 1 no, 2 yes).
/// Independent of the pending guest task; trusted host only. Does not execute app code.
///
/// Decodes the trusted host privacy state from the input buffer and updates the linked VM
/// without directly executing guest code. Returns `u32` status 0 or 1 for invalid privacy data
/// or missing VM. Consumes the input.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_privacy_update() -> u32 {
    consume_input(|s| {
        let state = privacy::PrivacyState::decode(&s.input)?;
        s.vm.as_mut().ok_or("not linked")?.update_privacy(state);
        Ok(vec![])
    })
}

/// Writes the encoded current privacy state of the linked VM to the output buffer. Returns
/// `u32` status 0 or 1 for a missing VM; does not change the privacy state.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_privacy_get() -> u32 {
    operation(|s| {
        Ok(s.vm
            .as_ref()
            .ok_or("not linked")?
            .privacy_state()
            .encode()
            .to_vec())
    })
}

/// Writes the linked VM persistent-state snapshot to the output buffer. Returns `u32` status 0
/// or 1 for missing VM or snapshot serialization errors. Reads persistent state without
/// restoring or clearing it.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_persist_snapshot() -> u32 {
    operation_with_output_limit(u32::MAX as usize, |s| {
        s.vm.as_ref().ok_or("not linked")?.persistent_snapshot()
    })
}

/// Restores persistent VM state from the snapshot in the input buffer. Returns `u32` status 0
/// or 1 for missing VM or restore validation errors. Consumes the input and updates persistent
/// state on success.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_persist_restore() -> u32 {
    consume_input_with_limit(None, |s| {
        s.vm.as_mut()
            .ok_or("not linked")?
            .restore_persistent(&s.input)?;
        Ok(vec![])
    })
}

/// Trusted host only. Input: component ID (16-byte little endian). Output: window handle u64.
///
/// Opens an additional component view from the trusted host input ID. Returns `u32` status 0 or
/// 1 for malformed IDs, missing VM or view-opening errors. Writes the little-endian `u64`
/// handle on success, updates the view lifecycle and consumes the input.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_view_open() -> u32 {
    consume_input(|s| {
        let id = Id::new(u128::from_le_bytes(
            s.input.as_slice().try_into().map_err(|_| "component ID")?,
        ))?;
        Ok(s.vm
            .as_mut()
            .ok_or("not linked")?
            .open_view(id)?
            .to_le_bytes()
            .to_vec())
    })
}

/// Closes the additional view identified by an eight-byte little-endian window handle in the
/// input buffer. Returns `u32` status 0 or 1 for malformed input, missing VM or close errors.
/// Consumes the input and updates the view lifecycle.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_view_close() -> u32 {
    consume_input(|s| {
        let id = u64::from_le_bytes(s.input.as_slice().try_into().map_err(|_| "window handle")?);
        s.vm.as_mut().ok_or("not linked")?.close_view(id)?;
        Ok(vec![])
    })
}

/// Writes the current view roots as a little-endian `u64` count followed by pairs of
/// little-endian window handles (`u64`) and node IDs (`u64`). Returns `u32` status 0 or 1 for a
/// missing VM. Does not alter the view tree.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_view_roots() -> u32 {
    operation(|s| {
        let roots = s.vm.as_ref().ok_or("not linked")?.view_roots();
        let mut out = (roots.len() as u64).to_le_bytes().to_vec();
        for (h, node) in roots {
            out.extend(h.to_le_bytes());
            out.extend(node.to_le_bytes());
        }
        Ok(out)
    })
}

/// Cancels a guest task identified by the eight-byte little-endian host request sequence in the
/// input buffer. Returns `u32` status 0 or 1 for malformed input, missing VM or a stale
/// request. Consumes the input and may discard pending task state.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_task_cancel() -> u32 {
    consume_input(|s| {
        let seq = u64::from_le_bytes(
            s.input
                .as_slice()
                .try_into()
                .map_err(|_| "request sequence")?,
        );
        s.vm.as_mut().ok_or("not linked")?.cancel_task(seq)?;
        Ok(vec![])
    })
}

/// Trusted host only. Input u64 window handle, 0 = Main. No extra WASM imports.
///
/// Suspends the window identified by the trusted host input handle. Returns `u32` status 0 or 1
/// for invalid handle data, missing VM or lifecycle errors. Consumes the input and updates
/// window suspension state.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_view_suspend() -> u32 {
    consume_input(|s| {
        let h = u64::from_le_bytes(s.input.as_slice().try_into().map_err(|_| "window handle")?);
        s.vm.as_mut().ok_or("not linked")?.suspend_window(h)?;
        Ok(vec![])
    })
}

/// Resumes the window identified by the trusted host input handle. Returns `u32` status 0 or 1
/// for invalid handle data, missing VM or lifecycle errors. Consumes the input and updates
/// window suspension state.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_view_resume() -> u32 {
    consume_input(|s| {
        let h = u64::from_le_bytes(s.input.as_slice().try_into().map_err(|_| "window handle")?);
        s.vm.as_mut().ok_or("not linked")?.resume_window(h)?;
        Ok(vec![])
    })
}

/// Trusted host only. Input u64 request sequence; output UTF-8 library identity or empty for app.
///
/// Resolves the pending host request identified by the eight-byte little-endian sequence in the
/// input buffer. Returns `u32` status 0 or 1 for malformed input, missing VM or stale request.
/// Writes the originating library identity as UTF-8 bytes or empty bytes for the application;
/// consumes input but not the request.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "C" fn nexa_pending_origin() -> u32 {
    consume_input(|s| {
        let seq = u64::from_le_bytes(
            s.input
                .as_slice()
                .try_into()
                .map_err(|_| "request sequence")?,
        );
        Ok(s.vm
            .as_ref()
            .ok_or("not linked")?
            .pending_origin(seq)?
            .unwrap_or("")
            .as_bytes()
            .to_vec())
    })
}

/// Tests that staging beyond the former aggregate limit still validates the application.
/// The invalid application must not be installed.
#[cfg(test)]
#[test]
fn reverse_order_staged_binaries_validate_app() {
    let mut s = Session::new();
    for i in 0..4 {
        s.libs.push((format!("lib{i}"), vec![0; 8 * 1024 * 1024]));
    }
    s.input = vec![0; 1];
    assert!(load_app(&mut s, None).is_err());
    assert!(s.app.is_none());
}

/// Checks trusted memory budget decoding and rejection without modifying an accepted policy.
/// Panics if the ABI accepts malformed or out-of-range budgets.
#[cfg(test)]
#[test]
fn host_memory_configuration() {
    nexa_reset();
    SESSION.with(|s| {
        s.borrow_mut().input = [1024u32, 2048]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
    });
    assert_eq!(nexa_set_memory_limits(), 0);
    SESSION.with(|s| {
        let mut s = s.borrow_mut();
        assert_eq!(s.memory.task, 2048);
        assert!(s.input.is_empty());
        s.input = vec![0; 7];
    });
    assert_eq!(nexa_set_memory_limits(), 1);
    SESSION.with(|s| assert_eq!(s.borrow().memory.task, 2048));
    nexa_reset();
}
