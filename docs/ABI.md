# WebAssembly ABI

The interface of `nexavm.wasm` (crate `crates/nexa-wasm`, source file
`crates/nexa-wasm/src/wasm.rs`). The module imports nothing: the host writes bytes
into the guest, calls an export, and reads bytes back. The Web SDK
([sdk/web](../sdk/web/README.md)) implements the host side.

## Version and source pairing

`nexa_abi_version()` returns `0x00010000` (1.0.0, encoded as
`major << 16 | minor << 8 | patch`).

`nexa_abi_fingerprint()` writes a text fingerprint of the sources the module was
built from. The SDK carries the same value and refuses to work with a module that
does not match. `tools/sync_abi.py --write` regenerates the fingerprint and
`--check` verifies it. The Cargo build runs the check and fails when it is stale.
This document is one of the fingerprinted files.

## Calling convention

1. `nexa_input_size(len)` allocates a zero-filled input buffer.
2. `nexa_input_byte(index, value)` writes it, one byte per call.
3. An operation is called. It returns `0` on success and `1` on error.
4. `nexa_output_size()` and `nexa_output_byte(index)` read the result, or the UTF-8
   error text. `nexa_output_byte` returns `256` for an index outside the buffer.

One WebAssembly instance holds one session: the staged binaries, the registry and at
most one VM. `nexa_reset()` discards all of it. The ABI is not reentrant.

`nexa_entropy_word(index, word)` supplies one word of a 256-byte entropy batch.
Unused entropy is discarded after every operation.

All integers in payloads are little-endian.

## Order of a session

Stage, link, run. Calls marked "before link" fail once a VM exists.

### Before link

| Export | Input |
|---|---|
| `nexa_load_app` | Application binary. |
| `nexa_load_app_as(profile)` | Application binary that must have the given execution profile: `0x53` with UI, `0x2b` without. |
| `nexa_add_library` | `u64` alias length, UTF-8 alias, library binary. The alias must match the identity the library declares. An alias length of `0` takes the declared identity. |
| `nexa_register_contract` | UTF-8 host contract document. Replaces the staged registry. |
| `nexa_register_nsi` | UTF-8 rows of kind `nsi-function`, `nsi-event` or `host-event`. Declarations only; grants come from the contract document. |
| `nexa_set_memory_limits` | `u32` state budget, `u32` task budget, in logical bytes. `0` removes a cap. |
| `nexa_set_shared_budgets` | 27 bytes: VM-wide fuel, VM-wide logical memory, then the load budget, each as a presence byte and a `u64`. An absent field has a zero payload; a present zero is an allowance of zero. The load budget is what `nexa_requirements` and `nexa_link` may each use to read the binaries. |
| `nexa_set_host_capabilities(flags)` | No input. Bits: `1` text input, `2` text output, `4` UI, `8` source metadata of the whole program has been verified by the host. |

### Link

`nexa_link(fuel)` links the application and libraries against the registry. `fuel`
is the instruction quantum. On success the staged binaries, the input and the
registry are released.

### After link

| Export | Input | Output |
|---|---|---|
| `nexa_register_host_handlers` | 16-byte IDs of host functions the host implements. | |
| `nexa_disable_features` | Newline-separated feature names. Only tightens. | |
| `nexa_set_arguments` | Strings, each a `u64` byte length and UTF-8: the program name, then the arguments. Refused once the program has read them. Without it the list is `web://`. | |
| `nexa_set_environment` | Strings in the same form, alternating name and value. Replaces all variables. Refused once the program has used them. | |
| `nexa_invoke` | 16-byte function ID, then arguments. | Execution outcome. |
| `nexa_resume` | `u64` sequence, then at most one value. | Execution outcome. |
| `nexa_reject` | `u64` sequence. | |
| `nexa_poll` | | Execution outcome, or the single byte `2` when idle. |
| `nexa_clock_advance(milliseconds)` | No input. Elapsed time as reported by the host. | |
| `nexa_task_cancel` | `u64` request sequence of the task. | |
| `nexa_pending_requests` | | `u64` count, then `u64` sequences. |
| `nexa_pending_origin` | `u64` sequence. | UTF-8 library identity, empty for the application. |
| `nexa_language` | | One byte: the execution profile. Also works on a staged application. |

### NSI and system events

| Export | Input | Output |
|---|---|---|
| `nexa_resume_nsi` | `u64` sequence, then at most one value. | Execution outcome. |
| `nexa_reject_nsi` | `u64` sequence. | |
| `nexa_nsi_subscriptions` | | One byte "work can be polled", then per subscription: `u64` token, `u32` length, declaration row. |
| `nexa_nsi_event_enqueue` | `u64` token, then the event arguments. | |
| `nexa_host_event` | `u64` name length, the name `alias::name`, then the event arguments. | `u32`: subscriptions that received it. |

### Filesystem and network policy

`nexa_fs_configure` takes newline-separated fields, one of:

```text
mode\n<full|restricted|disabled>
share\n<path>\n<file|dir>\n<ro|rw>\n<token>\n<operation mask>
resources\n<path>
memory\n<path>\n<ro|rw>
unshare\n<path>\n<file|dir>
```

`nexa_fs_share_file` shares raw bytes as one file owned by the VM: one rights byte
(`0` read only, `1` writable), `u64` path length, UTF-8 path, file content.

`nexa_network_configure` takes newline-separated fields, one of:

```text
mode\n<full|restricted|disabled>
get-mode
allow\n<target>
revoke\n<target>
clear
list
provider\n<function ID>\n<modes>
tcp-live | udp-live | tls-live | websocket-live | webrtc-live | ssh-live
```

### UI

| Export | Input | Output |
|---|---|---|
| `nexa_ui_mount`, `nexa_ui_unmount` | | |
| `nexa_ui_suspend`, `nexa_ui_resume` | | |
| `nexa_ui_take` | | Encoded [patch batch](#patch-batch); reading consumes it. |
| `nexa_ui_dispatch` | `u64` generation, `u64` node, 16-byte event ID, arguments. | Execution outcome. |
| `nexa_event_enqueue` | Same as `nexa_ui_dispatch`; queues instead of running. | |
| `nexa_view_open` | 16-byte component ID. | `u64` window handle. |
| `nexa_view_close` | `u64` window handle. | |
| `nexa_view_suspend`, `nexa_view_resume` | `u64` window handle, `0` is the main view. | |
| `nexa_view_roots` | | `u64` count, then pairs of `u64` handle and `u64` node ID. |

### Persistence, privacy, contracts

| Export | Input | Output |
|---|---|---|
| `nexa_persist_snapshot` | | Snapshot bytes. |
| `nexa_persist_restore` | Snapshot bytes. | |
| `nexa_privacy_update` | 4 bytes: provider (0/1), focused, visible, screen locked (0 unknown, 1 no, 2 yes). | |
| `nexa_privacy_get` | | Current state. |
| `nexa_requirements` | | UTF-8 rows for what the loaded application and its libraries declare about the host. They grant nothing. |

## Execution outcome

The first byte is a tag.

| Tag | Meaning | Followed by |
|---|---|---|
| `0` | Completed | The result value, if the function returns one. |
| `1` | Host request | `u64` sequence, 16-byte function ID, argument values. |
| `3` | Paused after the instruction quantum | Nothing. |
| `4` | Waiting for a committed join | Nothing. |
| `5` | NSI request | `u64` sequence, `u32` length, declaration row, argument values. |

## Values

A value is its type, followed by its body. Live references (contexts, VStacks,
connections, subscriptions, functions) cannot cross the boundary.

Lengths and numbers of elements, written *count* below, are a width tag and the
number in the smallest width that holds it:

| Width tag | Number |
|---|---|
| `0x0b` | `u8` |
| `0x22` | `u16` |
| `0x23` | `u32` |
| `0x24` | `u64` |

A wider form than necessary is refused.

| Type tag | Type | Type operands | Body |
|---|---|---|---|
| `1` | `int` | | 8 bytes. |
| `2` | `bool` | | 1 byte. |
| `3` | `string` | | *count*, UTF-8. |
| `4` | array `T[n]` | *count*, element type | *count*, element bodies. |
| `5` | slice `T[]` | element type | *count*, element bodies. |
| `6` | `map[K, V]` | key type, value type | *count*, key and value bodies. |
| `7` | `?T` | element type | 1 presence byte, then the body if present. |
| `8` | struct | name, *count*, field name and type each | *count*, field bodies. |
| `9` | `error` | | 1 presence byte, then *count* and UTF-8 if present. |
| `10` | tuple | *count*, types | *count*, element bodies. |
| `11` | `byte` | | 1 byte. |
| `12` | `float64` | | 8 bytes. |
| `19` | enum | name, base (`11` byte, `1` int), *count*, name and number each | Number: 1 byte or 8 bytes, per base. |
| `20` to `25` | `float8`, `float16`, `float32`, `float128`, `float256`, `float512` | | 1, 2, 4, 16, 32, 64 bytes. |

Names inside a type are a *count* followed by UTF-8.

## Patch batch

A `u64` generation and a `u64` number of patches, then the patches. Each starts with a
tag; all but the first continue with the `u64` node.

| Tag | Patch | Followed by |
|---|---|---|
| `0` | Clear the view | Nothing, not even a node. |
| `1` | Create a node | 16-byte component ID, `u64` parent, 16-byte slot ID, one byte "sensitive". A root has the parent `2^64 - 1` and the slot ID `0`. |
| `2` | Set a property | 16-byte property ID, value. |
| `3` | Listen to an event | 16-byte event ID. |
| `4` | Remove a node | Nothing. |
| `5` | Move a node | `u64` index in the logical order. |
| `6` | Stop listening | 16-byte event ID. |
