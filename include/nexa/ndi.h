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
 * APPLY: existing Nexa UI batch (u64 generation, u16 count, patch stream).
 *        Apply atomically in order. Set uses the existing typed NXBC value.
 * ROOTS: u64 generation followed by zero or more (u64 window, u16 node) pairs.
 *        Full current root map, after APPLY; window zero is Main.
 * POLL: empty input; return IDLE with no output or exactly one message:
 *       EVENT: u8 0, u64 captured generation, u16 node, u128 event ID,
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
NEXA_NDI_EXPORT int32_t nexa_ndi_v1(uint32_t operation,
    const uint8_t *input, size_t input_len,
    const uint8_t **output, size_t *output_len);
#ifdef __cplusplus
}
#endif
#endif
