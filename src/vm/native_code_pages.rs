//! Host-owned W^X mappings. No callable pointer is exposed publicly; sealing
//! alone is not authorization to execute guest code.
#![allow(unsafe_code)]
use crate::Result;
use std::ptr::NonNull;

pub(super) struct CodePages {
    address: Option<NonNull<u8>>,
    mapped_len: usize,
    code_len: usize,
}

// SAFETY: the unique mapping is owned by this value, and once published its
// pages are immutable. No thread-local write permission or borrowed OS handle
// is used. Release requires exclusive access and no borrowed byte slices.
unsafe impl Send for CodePages {}
unsafe impl Sync for CodePages {}

fn rounded_len(len: usize, page: usize) -> Result<usize> {
    if len == 0 || page == 0 {
        return Err("invalid native code page size".into());
    }
    let pages = (len - 1) / page + 1;
    pages
        .checked_mul(page)
        .filter(|&n| n <= isize::MAX as usize)
        .ok_or_else(|| "native code page size overflow".into())
}

impl CodePages {
    pub(super) fn seal(code: &[u8], remaining: usize) -> Result<Self> {
        let mapped_len = rounded_len(code.len(), os::page_size()?)?;
        // The staging bytes are still charged while this mapping is created.
        if mapped_len > remaining {
            return Err("native code page budget exceeded".into());
        }
        let address = os::allocate(mapped_len)?;
        let mapping = Self {
            address: Some(address),
            mapped_len,
            code_len: code.len(),
        };
        // SAFETY: the fresh mapping is writable, at least code.len() bytes
        // long, and disjoint from the retained staging bytes. No slice or
        // executable entry is published until protection succeeds.
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), address.as_ptr(), code.len());
            os::make_executable(address, mapped_len)?;
        }
        Ok(mapping)
    }

    #[cfg_attr(not(feature = "native-execution"), allow(dead_code))]
    pub(super) fn bytes(&self) -> &[u8] {
        let address = self.address.expect("released native code pages");
        // SAFETY: the owned mapping remains readable, immutable and alive
        // for the borrow. Only the initialized code bytes are returned.
        unsafe { std::slice::from_raw_parts(address.as_ptr(), self.code_len) }
    }

    #[cfg_attr(not(feature = "native-execution"), allow(dead_code))]
    pub(super) fn allocated_bytes(&self) -> usize {
        self.mapped_len
    }

    pub(super) fn release(&mut self) -> Result<()> {
        if let Some(address) = self.address {
            // SAFETY: this is the original owned mapping; &mut self excludes
            // all byte borrows and scoped CPU calls.
            unsafe {
                os::release(address, self.mapped_len)?;
            }
            self.address = None;
        }
        Ok(())
    }
}

// SysV x86-64 entry boundary. Save the host's nonvolatile registers, bind
// r14/r15 to the two ABI areas, r13 to the checked offset (zero for ordinary
// leaves), and clear all other accessible guest GPRs.
// A verified leaf cannot access the host stack or change the base registers.
#[cfg(all(
    feature = "native-execution",
    target_arch = "x86_64",
    target_os = "linux",
    target_pointer_width = "64"
))]
std::arch::global_asm!(
    r#"
    .text
    .globl nexa_cpu_leaf_enter
    .hidden nexa_cpu_leaf_enter
    .type nexa_cpu_leaf_enter,@function
nexa_cpu_leaf_enter:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    push rdi
    mov r14, rsi
    mov r15, rdx
    mov r13, rcx
    xor eax, eax
    xor ebx, ebx
    xor ecx, ecx
    xor edx, edx
    xor esi, esi
    xor edi, edi
    xor ebp, ebp
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    xor r11d, r11d
    xor r12d, r12d
    call qword ptr [rsp]
    add rsp, 8
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret
    .size nexa_cpu_leaf_enter, .-nexa_cpu_leaf_enter
"#
);

// AAPCS64 entry boundary. The guest cannot write SP or x30 and the
// verifier reserves x27/x28 whenever ABI memory is accessed. Apple x18
// is left untouched and x29 points at the preserved frame record. Linux
// x18 is cleared for the guest and restored. x26 receives the checked
// byte offset (zero for ordinary leaves).
#[cfg(all(
    feature = "native-execution",
    target_arch = "aarch64",
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "macos")
))]
std::arch::global_asm!(r#"
    .text
    .p2align 2
    .if {linux}
    .globl nexa_cpu_leaf_enter
    .hidden nexa_cpu_leaf_enter
    .type nexa_cpu_leaf_enter,%function
nexa_cpu_leaf_enter:
    .else
    .globl _nexa_cpu_leaf_enter
    .private_extern _nexa_cpu_leaf_enter
_nexa_cpu_leaf_enter:
    .endif
    sub sp, sp, #112
    stp x19, x20, [sp, #0]
    stp x21, x22, [sp, #16]
    stp x23, x24, [sp, #32]
    stp x25, x26, [sp, #48]
    stp x27, x28, [sp, #64]
    stp x29, x30, [sp, #80]
    .if {linux}
    str x18, [sp, #96]
    mov x18, xzr
    .endif
    mov x30, x0
    mov x27, x1
    mov x28, x2
    mov x26, x3
    mov x0, xzr
    mov x1, xzr
    mov x2, xzr
    mov x3, xzr
    mov x4, xzr
    mov x5, xzr
    mov x6, xzr
    mov x7, xzr
    mov x8, xzr
    mov x9, xzr
    mov x10, xzr
    mov x11, xzr
    mov x12, xzr
    mov x13, xzr
    mov x14, xzr
    mov x15, xzr
    mov x16, xzr
    mov x17, xzr
    mov x19, xzr
    mov x20, xzr
    mov x21, xzr
    mov x22, xzr
    mov x23, xzr
    mov x24, xzr
    mov x25, xzr
    .if {linux}
    mov x29, xzr
    .else
    add x29, sp, #80
    .endif
    blr x30
    .if {linux}
    ldr x18, [sp, #96]
    .endif
    ldp x19, x20, [sp, #0]
    ldp x21, x22, [sp, #16]
    ldp x23, x24, [sp, #32]
    ldp x25, x26, [sp, #48]
    ldp x27, x28, [sp, #64]
    ldp x29, x30, [sp, #80]
    add sp, sp, #112
    ret
    .if {linux}
    .size nexa_cpu_leaf_enter, .-nexa_cpu_leaf_enter
    .endif
"#, linux = const cfg!(target_os = "linux") as u8);

// Linux AArch64: publish newly written instructions to the instruction
// cache before entering RX pages. The line sizes come from CTR_EL0.
#[cfg(all(
    target_arch = "aarch64",
    target_os = "linux",
    target_pointer_width = "64"
))]
std::arch::global_asm!(
    r#"
    .text
    .p2align 2
    .globl nexa_cpu_sync_icache
    .hidden nexa_cpu_sync_icache
    .type nexa_cpu_sync_icache,%function
nexa_cpu_sync_icache:
    add x1, x0, x1
    mrs x2, ctr_el0
    ubfx x3, x2, #16, #4
    mov x4, #4
    lsl x3, x4, x3
    sub x5, x3, #1
    bic x5, x0, x5
1:
    dc cvau, x5
    add x5, x5, x3
    cmp x5, x1
    b.lo 1b
    dsb ish
    and x3, x2, #15
    lsl x3, x4, x3
    sub x5, x3, #1
    bic x5, x0, x5
2:
    ic ivau, x5
    add x5, x5, x3
    cmp x5, x1
    b.lo 2b
    dsb ish
    isb
    ret
    .size nexa_cpu_sync_icache, .-nexa_cpu_sync_icache
"#
);

#[cfg(all(
    feature = "native-execution",
    target_pointer_width = "64",
    any(
        all(target_arch = "x86_64", target_os = "linux"),
        all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
    )
))]
impl CodePages {
    /// Caller must prove the retained code is a verified straight-line leaf,
    /// and that input/output point to the live ABI areas used in verification.
    pub(super) unsafe fn invoke_leaf(&self, input: *const u8, output: *mut u8) -> Result<()> {
        // Ordinary leaves retain the original zero-initialized register state.
        unsafe { self.invoke_indexed_leaf(input, output, 0) }
    }

    /// As for invoke_leaf; a nonzero offset additionally requires the exact
    /// verified input or output address prefix and a live, bounds-checked element view.
    pub(super) unsafe fn invoke_indexed_leaf(
        &self,
        input: *const u8,
        output: *mut u8,
        offset: usize,
    ) -> Result<()> {
        extern "C" {
            fn nexa_cpu_leaf_enter(
                code: *const u8,
                input: *const u8,
                output: *mut u8,
                offset: usize,
            );
        }
        let address = self.address.ok_or("released native code pages")?;
        unsafe {
            nexa_cpu_leaf_enter(address.as_ptr(), input, output, offset);
        }
        Ok(())
    }
}

// JIT entry boundary for macOS ARM64 (AAPCS64). Save the host's nonvolatile
// registers and the frame record, bind x27 to the slot area and x28 to the
// exit record, load the instruction allowance into x24 and clear the counter
// x25. The generated code never touches SP, x18, x29 or x30 and returns with
// RET after writing its exit record.
#[cfg(all(feature = "jit", target_arch = "aarch64", target_os = "macos"))]
std::arch::global_asm!(
    r#"
    .text
    .p2align 2
    .globl _nexa_jit_enter
    .private_extern _nexa_jit_enter
_nexa_jit_enter:
    sub sp, sp, #112
    stp x19, x20, [sp, #0]
    stp x21, x22, [sp, #16]
    stp x23, x24, [sp, #32]
    stp x25, x26, [sp, #48]
    stp x27, x28, [sp, #64]
    stp x29, x30, [sp, #80]
    add x29, sp, #80
    mov x27, x1
    mov x28, x2
    ldr x24, [x2, #8]
    mov x25, xzr
    blr x0
    ldp x19, x20, [sp, #0]
    ldp x21, x22, [sp, #16]
    ldp x23, x24, [sp, #32]
    ldp x25, x26, [sp, #48]
    ldp x27, x28, [sp, #64]
    ldp x29, x30, [sp, #80]
    add sp, sp, #112
    ret
"#
);

#[cfg(all(feature = "jit", target_arch = "aarch64", target_os = "macos"))]
impl CodePages {
    /// Enter generated JIT code at `offset`. The caller must have verified the
    /// code with the JIT profile, `offset` must be an entry the generator
    /// recorded, `slots` must hold at least as many words as the code was
    /// verified for, and `exit` must point at the writable exit record
    /// with the run's string and value tables and the helper addresses.
    pub(super) unsafe fn invoke_jit(
        &self,
        offset: usize,
        slots: *mut u64,
        exit: *mut u64,
    ) -> Result<()> {
        extern "C" {
            fn nexa_jit_enter(entry: *const u8, slots: *mut u64, exit: *mut u64);
        }
        let address = self.address.ok_or("released native code pages")?;
        if offset >= self.code_len || offset % 4 != 0 {
            return Err("invalid JIT entry offset".into());
        }
        unsafe {
            nexa_jit_enter(address.as_ptr().add(offset), slots, exit);
        }
        Ok(())
    }
}

impl Drop for CodePages {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(all(
    target_pointer_width = "64",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "netbsd"
    )
))]
mod os {
    use super::*;
    use std::{ffi::c_void, io, ptr};

    // POSIX interfaces on the supported 64-bit targets (64-bit off_t).
    // Android and the BSDs do not currently have a direct libc dependency.
    extern "C" {
        fn getpagesize() -> i32;
        fn mmap(
            address: *mut c_void,
            len: usize,
            prot: i32,
            flags: i32,
            fd: i32,
            offset: i64,
        ) -> *mut c_void;
        fn mprotect(address: *mut c_void, len: usize, prot: i32) -> i32;
        fn munmap(address: *mut c_void, len: usize) -> i32;
        #[cfg(target_os = "macos")]
        fn sys_icache_invalidate(address: *const c_void, len: usize);
    }
    const READ: i32 = 1;
    const WRITE: i32 = 2;
    const EXEC: i32 = 4;
    const PRIVATE: i32 = 2;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const ANONYMOUS: i32 = 0x20;
    #[cfg(any(target_os = "macos", target_os = "freebsd", target_os = "netbsd"))]
    const ANONYMOUS: i32 = 0x1000;

    pub(super) fn page_size() -> Result<usize> {
        // SAFETY: getpagesize takes no arguments.
        let size = unsafe { getpagesize() };
        if size <= 0 {
            return Err("native code page size unavailable".into());
        }
        Ok(size as usize)
    }

    pub(super) fn allocate(len: usize) -> Result<NonNull<u8>> {
        // On Linux/Android, READ_IMPLIES_EXEC can turn a read request into
        // execute permission. Only request WRITE during initialization there.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let prot = WRITE;
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let prot = READ | WRITE;
        // NetBSD PaX may require declaring future maximum permissions. These
        // bits declare permitted transitions, not active page permissions.
        #[cfg(target_os = "netbsd")]
        let prot = prot | ((READ | WRITE | EXEC) << 3);
        // SAFETY: anonymous private mapping, OS-selected address, checked len.
        let raw = unsafe { mmap(ptr::null_mut(), len, prot, PRIVATE | ANONYMOUS, -1, 0) };
        if raw as isize == -1 {
            return Err(io::Error::last_os_error().to_string());
        }
        if let Some(address) = NonNull::new(raw.cast::<u8>()) {
            return Ok(address);
        }
        // A successful mapping at address zero cannot back a Rust slice.
        unsafe {
            munmap(raw, len);
        }
        Err("native code mapping returned a null address".into())
    }

    pub(super) unsafe fn make_executable(address: NonNull<u8>, len: usize) -> Result<()> {
        // Never request WRITE and EXEC together. If the host policy denies
        // this transition, fail closed; do not bypass it using RWX or aliases.
        if unsafe { mprotect(address.as_ptr().cast(), len, READ | EXEC) } != 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        #[cfg(target_os = "macos")]
        unsafe {
            sys_icache_invalidate(address.as_ptr().cast(), len);
        }
        #[cfg(all(target_arch = "aarch64", target_os = "linux"))]
        {
            extern "C" {
                fn nexa_cpu_sync_icache(address: *const u8, len: usize);
            }
            // The mapping is live, readable and executable. Its entire
            // nonempty page range was initialized before publication.
            unsafe {
                nexa_cpu_sync_icache(address.as_ptr(), len);
            }
        }
        // ARM64 cache synchronization on the remaining platforms must be
        // qualified before CPU execution is enabled there.
        Ok(())
    }

    pub(super) unsafe fn release(address: NonNull<u8>, len: usize) -> Result<()> {
        if unsafe { munmap(address.as_ptr().cast(), len) } != 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}

#[cfg(all(
    target_pointer_width = "64",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    target_os = "windows"
))]
mod os {
    use super::*;
    use std::{ffi::c_void, io, mem::MaybeUninit, ptr};
    const MEM_COMMIT: u32 = 0x1000;
    const MEM_RESERVE: u32 = 0x2000;
    const MEM_RELEASE: u32 = 0x8000;
    const PAGE_READWRITE: u32 = 0x04;
    const PAGE_EXECUTE_READ: u32 = 0x20;

    #[repr(C)]
    struct SystemInfo {
        architecture: u32, // SYSTEM_INFO union (two WORDs or one DWORD)
        page_size: u32,
        minimum_address: *mut c_void,
        maximum_address: *mut c_void,
        active_processor_mask: usize,
        processor_count: u32,
        processor_type: u32,
        allocation_granularity: u32,
        processor_level: u16,
        processor_revision: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemInfo(info: *mut SystemInfo);
        fn VirtualAlloc(
            address: *mut c_void,
            size: usize,
            kind: u32,
            protection: u32,
        ) -> *mut c_void;
        fn VirtualProtect(address: *mut c_void, size: usize, protection: u32, old: *mut u32)
            -> i32;
        fn VirtualFree(address: *mut c_void, size: usize, kind: u32) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn FlushInstructionCache(process: *mut c_void, address: *const c_void, size: usize) -> i32;
    }

    pub(super) fn page_size() -> Result<usize> {
        let mut info = MaybeUninit::<SystemInfo>::zeroed();
        // SAFETY: writable SYSTEM_INFO storage with the native Windows layout.
        unsafe {
            GetSystemInfo(info.as_mut_ptr());
        }
        let size = unsafe { info.assume_init() }.page_size;
        if size == 0 {
            return Err("native code page size unavailable".into());
        }
        Ok(size as usize)
    }
    pub(super) fn allocate(len: usize) -> Result<NonNull<u8>> {
        // SAFETY: fresh private allocation, OS-selected address, checked len.
        let raw = unsafe {
            VirtualAlloc(
                ptr::null_mut(),
                len,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
        };
        NonNull::new(raw.cast()).ok_or_else(|| io::Error::last_os_error().to_string())
    }
    pub(super) unsafe fn make_executable(address: NonNull<u8>, len: usize) -> Result<()> {
        let mut old = 0;
        if unsafe { VirtualProtect(address.as_ptr().cast(), len, PAGE_EXECUTE_READ, &mut old) } == 0
        {
            return Err(io::Error::last_os_error().to_string());
        }
        if unsafe { FlushInstructionCache(GetCurrentProcess(), address.as_ptr().cast(), len) } == 0
        {
            return Err(io::Error::last_os_error().to_string());
        }
        Ok(())
    }
    pub(super) unsafe fn release(address: NonNull<u8>, _len: usize) -> Result<()> {
        if unsafe { VirtualFree(address.as_ptr().cast(), 0, MEM_RELEASE) } == 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}

#[cfg(not(all(
    target_pointer_width = "64",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(
        target_os = "windows",
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "netbsd"
    )
)))]
mod os {
    use super::*;
    pub(super) fn page_size() -> Result<usize> {
        Err("native code page protection unavailable".into())
    }
    pub(super) fn allocate(_: usize) -> Result<NonNull<u8>> {
        Err("native code page protection unavailable".into())
    }
    pub(super) unsafe fn make_executable(_: NonNull<u8>, _: usize) -> Result<()> {
        Err("native code page protection unavailable".into())
    }
    pub(super) unsafe fn release(_: NonNull<u8>, _: usize) -> Result<()> {
        Err("native code page protection unavailable".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_page_rounding_checks_overflow() {
        assert_eq!(rounded_len(1, 4096).unwrap(), 4096);
        assert_eq!(rounded_len(4096, 4096).unwrap(), 4096);
        assert_eq!(rounded_len(4097, 4096).unwrap(), 8192);
        assert!(rounded_len(0, 4096).is_err());
        assert!(rounded_len(1, 0).is_err());
        assert!(rounded_len(usize::MAX, 4096).is_err());
    }
    #[cfg(all(
        target_os = "linux",
        target_pointer_width = "64",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn native_pages_are_writable_then_executable_but_never_both() {
        fn permissions(address: usize) -> Option<String> {
            std::fs::read_to_string("/proc/self/maps")
                .unwrap()
                .lines()
                .find_map(|line| {
                    let mut fields = line.split_whitespace();
                    let (start, end) = fields.next()?.split_once('-')?;
                    let start = usize::from_str_radix(start, 16).ok()?;
                    let end = usize::from_str_radix(end, 16).ok()?;
                    (start <= address && address < end).then(|| fields.next().unwrap().to_string())
                })
        }
        let size = os::page_size().unwrap();
        let address = os::allocate(size).unwrap();
        let mut pages = CodePages {
            address: Some(address),
            mapped_len: size,
            code_len: 1,
        };
        let before = permissions(address.as_ptr() as usize).unwrap();
        assert!(before.contains('w') && !before.contains('x'));
        unsafe {
            address.as_ptr().write(0x12);
            os::make_executable(address, size).unwrap();
        }
        let after = permissions(address.as_ptr() as usize).unwrap();
        assert!(after.contains('r') && after.contains('x') && !after.contains('w'));
        assert_eq!(pages.bytes(), &[0x12]);
        pages.release().unwrap();
        assert!(pages.address.is_none());
    }
}
