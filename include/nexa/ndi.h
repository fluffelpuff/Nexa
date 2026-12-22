#ifndef NEXA_NDI_H
#define NEXA_NDI_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
#if defined(_WIN32)
#define NEXA_NDI_EXPORT __declspec(dllexport)
#elif defined(__GNUC__) || defined(__clang__)
#define NEXA_NDI_EXPORT __attribute__((visibility("default")))
#else
#define NEXA_NDI_EXPORT
#endif

enum nexa_ndi_operation {
    NEXA_NDI_MANIFEST = 0,
    NEXA_NDI_APPLY = 1,
    NEXA_NDI_POLL = 2,
    NEXA_NDI_ROOTS = 3,
    NEXA_NDI_SHUTDOWN = 4
};
enum nexa_ndi_status {
    NEXA_NDI_OK = 0,
    NEXA_NDI_IDLE = 1,
    NEXA_NDI_ERROR = -1
};
enum nexa_ndi_message {
    NEXA_NDI_EVENT = 0,
    NEXA_NDI_CLOSE = 1,
    NEXA_NDI_OPEN_VIEW = 2,
    NEXA_NDI_CLOSE_VIEW = 3
};
/* ABI v1. All calls are serialized on the runtime's UI thread. The provider
 * may run internal threads but may not call back into the VM or unwind across
 * the ABI. Input is borrowed until return. Output remains owned by the provider
 * and valid until its next dispatch; the host copies it. No cross-side frees.
 * Empty spans must not be dereferenced. All numeric wire fields are little endian.
 *
 * MANIFEST: empty input; UTF-8 component/property/event/slot contract rows.
 * APPLY: existing Nexa UI batch (u64 generation, u64 count, patch stream).
 *        A patch is a byte for its kind followed by
 *          0 clear, 1 create: u64 node, u128 component, u64 parent, u128 slot,
 *          u8 sensitive (parent UINT64_MAX and slot 0 for a root), 2 set: u64
 *          node, u128 property, typed value, 3 listen and 6 unlisten: u64 node,
 *          u128 event, 4 remove: u64 node, 5 move: u64 node, u64 index.
 *        Apply atomically in order. The typed NXBC value starts with its type;
 *        counts and lengths inside it are read with nexa_ndi_uint.
 * ROOTS: u64 generation followed by zero or more (u64 window, u64 node) pairs.
 *        Full current root map, after APPLY; window zero is Main.
 * POLL: empty input; return IDLE with no output or exactly one message:
 *       EVENT: u8 0, u64 captured generation, u64 node, u128 event ID,
 *              then a sequence of typed NXBC arguments, possibly empty.
 *       CLOSE: u8 1, no other bytes (end the application).
 *       OPEN_VIEW: u8 2, u128 exported local component ID.
 *       CLOSE_VIEW: u8 3, u64 window handle (0 ends the application).
 *       Must be nonblocking; pump native UI events on this call. Never relabel
 *       queued events with a new generation. Drop obsolete renderer events.
 * SHUTDOWN: empty input; destroy UI resources, stop and join all threads.
 *           Must tolerate partial init and errors. Only OK allows unloading.
 *
 * APPLY, ROOTS and SHUTDOWN must return OK with empty output, or ERROR.
 * IDLE is valid only for POLL. Error/idle must set output_len to zero.
 */

/* Reads a count or length at *cursor and moves *cursor and *left behind it.
 * A tag gives its width of 1, 2, 4 or 8 bytes. Returns 0 for invalid input. */
static inline int nexa_ndi_uint(const uint8_t **cursor, size_t *left, uint64_t *value) {
    size_t width, i;
    if (!*left) return 0;
    switch (**cursor) {
    case 0x0b: width = 1; break;
    case 0x22: width = 2; break;
    case 0x23: width = 4; break;
    case 0x24: width = 8; break;
    default: return 0;
    }
    if (*left - 1 < width) return 0;
    *value = 0;
    for (i = 0; i < width; ++i) *value |= (uint64_t)(*cursor)[1 + i] << (8 * i);
    *cursor += 1 + width;
    *left -= 1 + width;
    return 1;
}

NEXA_NDI_EXPORT int32_t nexa_ndi_v1(uint32_t operation,
    const uint8_t *input, size_t input_len,
    const uint8_t **output, size_t *output_len);
#ifdef __cplusplus
}
#endif
#endif
