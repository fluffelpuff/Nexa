//! Shared format capacities, budget defaults and remaining host safety guards.
//! Counts, lengths and indices are 64-bit values. What a program may use is decided by
//! the budgets of the VM, not by the format.
use crate::Result;

/// The largest size this platform can allocate. Larger counts cannot be represented.
pub const FORMAT_COUNT: usize = isize::MAX as usize;
pub const MAX_PATH: usize = FORMAT_COUNT;
pub const MAX_TIMER_MS: u32 = u32::MAX;
pub const MAX_ABI_BYTES: u32 = u32::MAX;
/// Arguments and results on their way between the VM and its host. In the browser they
/// have to fit into its 32-bit memory.
pub const HOST_PAYLOAD_BYTES: usize = if cfg!(target_arch = "wasm32") {
    (u32::MAX - 32) as usize
} else {
    FORMAT_COUNT
};
pub const MAX_FOREIGN_CONTRACTS: usize = FORMAT_COUNT;
pub const MAX_FOREIGN_FILE_BYTES: u32 = u32::MAX;

/// The all-ones value is reserved for saturated size accounting on wasm32.
pub const MAX_MEMORY_BUDGET: usize = usize::MAX - 1;
pub const DEFAULT_QUANTUM: u32 = 100_000;

// Native host transport policy, separate from guest resource budgets.
pub const DEFAULT_RUNTIME_IPC_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_RUNTIME_SHUTDOWN_GRACE_MS: u64 = 200;

// These protect host work not currently charged to a VM budget. Keep them
// separate from format capacities until those paths have budget accounting.
pub const NBP_PAYLOAD_BUDGET: usize = 8_388_608;
pub const NBP_ARGUMENT_COUNT: usize = 65_535;
/// Bytes of a text or path. The adapters of NBP version 1 know only 16-bit lengths.
pub const NBP_TEXT: usize = 65_535;
pub const NBP_CONTRACT_COUNT: usize = NBP_PAYLOAD_BUDGET; // At least one byte per contract.
pub const ADAPTER_TYPE_DEPTH_GUARD: usize = 64;
/// Bytes that the type references of a binary may expand to if the host sets no load
/// budget. A larger binary may use [`TABLE_EXPANSION_FACTOR`] times its own size.
pub const NXBC_TABLE_EXPANSION_BUDGET: usize = 64 * 1024 * 1024;
pub const TABLE_EXPANSION_FACTOR: usize = 64;
pub const NETWORK_QUEUE_ENTRIES: usize = 256;
/// One received message or response body. The host buffers it before the VM sees it.
pub const NETWORK_MESSAGE_BYTES: usize = 268_435_456;
/// A receive call on a stream returns what has arrived, at most this much at once.
pub const NETWORK_CHUNK_BYTES: usize = 65_536;
/// Base58 converts in quadratic time and cannot be interrupted.
pub const BASE58_BYTES_GUARD: usize = 65_535;
pub const MEMORY_FILE_BYTES_GUARD: usize = 64 * 1024 * 1024;
pub const ENVIRONMENT_BYTES_GUARD: usize = 16 * 1024 * 1024;
pub const FLOAT_LITERAL_DIGITS_GUARD: usize = 4096;
pub const FLOAT_LITERAL_EXPONENT_GUARD: u32 = 4096;
pub const WASM_FEATURE_INPUT_GUARD: usize = 1024;

// The compiler expands types and generics. These stop an expansion without an end; they do
// not depend on the format and are far above what a source file can spell out.
pub const TYPE_PARTS_GUARD: usize = 1_000_000;
pub const SPECIALIZATION_GUARD: usize = 1_000_000;

std::thread_local! {
    static ALLOWANCE: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
    static LOAD: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Runs `load`, which may use at most `bytes` logical bytes for the binaries it reads and
/// the instructions, types and values it builds from them. `None` sets no limit. The
/// bytes are counted before they are allocated; they are not the size of the process.
pub fn with_load_budget<T>(bytes: Option<u64>, load: impl FnOnce() -> Result<T>) -> Result<T> {
    struct Outer(Option<u64>);
    impl Drop for Outer {
        fn drop(&mut self) {
            LOAD.set(self.0);
        }
    }
    let _outer = Outer(LOAD.replace(bytes));
    load()
}

/// Counts `bytes` against the load budget, if there is one.
pub(crate) fn charge_load(bytes: usize) -> Result<()> {
    if let Some(left) = LOAD.get() {
        let left = left
            .checked_sub(wide(bytes))
            .ok_or("load budget exceeded")?;
        LOAD.set(Some(left));
    }
    Ok(())
}

/// What the types of a binary of `size` bytes may expand to.
pub(crate) fn table_expansion(size: usize) -> usize {
    match LOAD.get() {
        Some(left) => position(left),
        None => size
            .saturating_mul(TABLE_EXPANSION_FACTOR)
            .max(NXBC_TABLE_EXPANSION_BUDGET),
    }
}

/// The memory a library function may still use, for as long as this value lives. The
/// functions compute their results before the VM can charge them, so those whose result
/// can be much larger than their arguments ask [`admit`] first.
pub struct Allowance(usize);
impl Allowance {
    pub fn new(bytes: usize) -> Self {
        Self(ALLOWANCE.replace(bytes))
    }
}
impl Drop for Allowance {
    fn drop(&mut self) {
        ALLOWANCE.set(self.0);
    }
}

/// Checks `count` elements of `size` bytes against the memory budget before they are
/// allocated.
pub fn admit(count: usize, size: usize) -> Result<()> {
    match count.checked_mul(size) {
        Some(bytes) if bytes <= ALLOWANCE.get().min(FORMAT_COUNT) => Ok(()),
        _ => Err("memory budget exceeded".into()),
    }
}

/// What [`admit`] allows at most.
pub fn allowance() -> usize {
    ALLOWANCE.get()
}

/// An empty list with room for `count` elements. A size that the budget, the address
/// space or the system does not have is an error and does not end the process.
pub fn room<T>(count: usize) -> Result<Vec<T>> {
    admit(count, std::mem::size_of::<T>())?;
    let mut list = Vec::new();
    list.try_reserve_exact(count).map_err(|_| "out of memory")?;
    Ok(list)
}

/// `count` zero bytes, see [`room`].
pub fn zeros(count: usize) -> Result<Vec<u8>> {
    let mut bytes = room(count)?;
    bytes.resize(count, 0);
    Ok(bytes)
}

/// A length that a program passes to a library function.
pub fn length(n: i64) -> Result<usize> {
    if n < 0 {
        return Err("invalid length".into());
    }
    // A length that only a larger address space has is the same error on every platform.
    usize::try_from(n)
        .ok()
        .filter(|n| *n <= FORMAT_COUNT)
        .ok_or_else(|| "out of memory".into())
}

/// The position a 64-bit index addresses. An index beyond the address space becomes the
/// largest position, which no list has, so that a lookup fails and never wraps.
pub fn position(index: u64) -> usize {
    usize::try_from(index).unwrap_or(usize::MAX)
}
/// A count or index in its platform-independent form.
pub fn wide(value: usize) -> u64 {
    value as u64
}
pub fn size32(value: usize) -> Result<u32> {
    u32::try_from(value).map_err(|_| "size overflow".into())
}
pub fn add_size(a: usize, b: usize) -> Result<usize> {
    a.checked_add(b).ok_or_else(|| "size overflow".into())
}
