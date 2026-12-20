//! Shared format capacities, budget defaults and remaining host safety guards.
//! Format capacities follow their encoded types; they are not VM resource budgets.
use crate::Result;

pub const FORMAT_COUNT: usize = u16::MAX as usize;
pub const MAX_CODE: usize = FORMAT_COUNT;
pub const MAX_LOCALS: usize = FORMAT_COUNT;
pub const MAX_NAME: usize = FORMAT_COUNT;
pub const MAX_PATH: usize = FORMAT_COUNT;
pub const MAX_TEXT: usize = FORMAT_COUNT;
pub const MAX_COLLECTION: usize = FORMAT_COUNT;
pub const MAX_VALUE_BYTES: usize = usize::MAX;
pub const MAX_NODES: usize = MAX_TEMPLATE_NODES;
pub const MAX_BINDINGS: usize = FORMAT_COUNT;
pub const MAX_EVENTS: usize = FORMAT_COUNT;
pub const MAX_EVENT_ARGS: usize = FORMAT_COUNT;
pub const MAX_COMPONENTS: usize = FORMAT_COUNT;
pub const MAX_TEMPLATE_NODES: usize = FORMAT_COUNT;
pub const MAX_TEMPLATE_TIMERS: usize = FORMAT_COUNT;
pub const MAX_TIMER_MS: u32 = u32::MAX;
pub const MAX_ABI_BYTES: u32 = u32::MAX;
pub const MAX_FOREIGN_CONTRACTS: usize = FORMAT_COUNT;
pub const MAX_FOREIGN_FILE_BYTES: u32 = u32::MAX;

/// The all-ones value is reserved for saturated size accounting on wasm32.
pub const MAX_MEMORY_BUDGET: usize = (u32::MAX - 1) as usize;
pub const DEFAULT_QUANTUM: u32 = 100_000;

// Native host transport policy, separate from guest resource budgets.
pub const DEFAULT_RUNTIME_IPC_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_RUNTIME_SHUTDOWN_GRACE_MS: u64 = 200;

// These protect host work not currently charged to a VM budget. Keep them
// separate from format capacities until those paths have budget accounting.
pub const NBP_PAYLOAD_BUDGET: usize = 8_388_608;
pub const NBP_ARGUMENT_COUNT: usize = FORMAT_COUNT;
pub const NBP_CONTRACT_COUNT: usize = NBP_PAYLOAD_BUDGET; // At least one byte per contract.
pub const ADAPTER_TYPE_DEPTH_GUARD: usize = 64;
pub const NXBC_TABLE_EXPANSION_BUDGET: usize = 64 * 1024 * 1024;
pub const NETWORK_QUEUE_ENTRIES: usize = 256;
pub const MEMORY_FILE_BYTES_GUARD: usize = MAX_TEXT * 1024;
pub const FLOAT_LITERAL_DIGITS_GUARD: usize = 4096;
pub const FLOAT_LITERAL_EXPONENT_GUARD: u32 = 4096;
pub const WASM_FEATURE_INPUT_GUARD: usize = 1024;

/// Convert a count or length to its actual NXBC field type, never truncate.
pub fn count16(value: usize) -> Result<u16> {
    u16::try_from(value).map_err(|_| "count overflow".into())
}
pub fn size32(value: usize) -> Result<u32> {
    u32::try_from(value).map_err(|_| "size overflow".into())
}
pub fn add_size(a: usize, b: usize) -> Result<usize> {
    a.checked_add(b).ok_or_else(|| "size overflow".into())
}
