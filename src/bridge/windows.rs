//! Local connected pipe pair. The trusted launcher transfers only the peer
//! handle to its adapter; the pipe name is not an authentication credential.
use super::Transport;
use crate::Result;
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, RawHandle},
    },
    ptr,
};

const PIPE_ACCESS_DUPLEX: u32 = 3;
const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
const PIPE_REJECT_REMOTE_CLIENTS: u32 = 8; // byte mode, blocking wait
const ERROR_PIPE_CONNECTED: i32 = 535;
const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
const SECURITY_SQOS_PRESENT: u32 = 0x0010_0000;

#[repr(C)]
struct SecurityAttributes {
    length: u32,
    descriptor: *mut c_void,
    inherit: i32,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max_instances: u32,
        out_buffer: u32,
        in_buffer: u32,
        timeout: u32,
        attributes: *mut SecurityAttributes,
    ) -> RawHandle;
    fn ConnectNamedPipe(pipe: RawHandle, overlapped: *mut c_void) -> i32;
    fn GetNamedPipeClientProcessId(pipe: RawHandle, pid: *mut u32) -> i32;
    fn GetNamedPipeServerProcessId(pipe: RawHandle, pid: *mut u32) -> i32;
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
}
#[link(name = "advapi32")]
extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        revision: u32,
        descriptor: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
}

struct Descriptor(*mut c_void);
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: this buffer was allocated by the Windows SDDL conversion API.
        unsafe {
            LocalFree(self.0);
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
fn error() -> String {
    io::Error::last_os_error().to_string()
}

/// Create both ends in the host process before handing a connected endpoint to
/// an adapter. No inheritable handle or reusable listener is exposed. A failed
/// identity check or a competing client causes creation to fail closed.
pub fn named_pipe_pair() -> Result<(Transport<File, File>, File)> {
    let mut random = [0u8; 16];
    getrandom::getrandom(&mut random).map_err(|e| e.to_string())?;
    let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let name = format!(r"\\.\pipe\nexa-nbp-{}-{suffix}", std::process::id());
    let name_w = wide(&name);
    // Protected DACL: owner and LocalSystem only; no default Everyone access.
    let sddl = wide("D:P(A;;GA;;;OW)(A;;GA;;;SY)");
    let mut descriptor = ptr::null_mut();
    // SAFETY: the string is NUL-terminated and the output pointer is valid.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(error());
    }
    let descriptor = Descriptor(descriptor);
    let mut attributes = SecurityAttributes {
        length: std::mem::size_of::<SecurityAttributes>() as u32,
        descriptor: descriptor.0,
        inherit: 0,
    };
    // SAFETY: name and security attributes remain alive for the call.
    let raw = unsafe {
        CreateNamedPipeW(
            name_w.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            0,
            &mut attributes,
        )
    };
    if raw as isize == -1 {
        return Err(error());
    }
    // SAFETY: successful CreateNamedPipeW returns an owned file handle.
    let host = unsafe { File::from_raw_handle(raw) };
    drop(descriptor);
    // Connect ourselves, without allowing the server to impersonate the client.
    // No retry on busy: another process may have attempted to connect.
    let peer = OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
        .open(&name)
        .map_err(|e| e.to_string())?;
    // SAFETY: the retained peer already opened this single pipe instance.
    if unsafe { ConnectNamedPipe(host.as_raw_handle(), ptr::null_mut()) } == 0 {
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(ERROR_PIPE_CONNECTED) {
            return Err(e.to_string());
        }
    }
    let mut client_pid = 0;
    let mut server_pid = 0;
    // SAFETY: both file handles and output pointers are valid.
    if unsafe { GetNamedPipeClientProcessId(host.as_raw_handle(), &mut client_pid) } == 0 {
        return Err(error());
    }
    if unsafe { GetNamedPipeServerProcessId(peer.as_raw_handle(), &mut server_pid) } == 0 {
        return Err(error());
    }
    let pid = std::process::id();
    if client_pid != pid || server_pid != pid {
        return Err("NBP named pipe peer identity mismatch".into());
    }
    let reader = host.try_clone().map_err(|e| e.to_string())?;
    Ok((Transport::new(reader, host), peer))
}
