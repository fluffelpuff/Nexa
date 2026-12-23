#ifndef NEXA_NSI_H
#define NEXA_NSI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif
/* Built with -DNEXA_NSI_EMBED=name the provider is linked into nxvm itself:
 * nexa_nsi_v1 becomes nexa_nsi_v1_name and is not exported, so several
 * embedded providers can coexist. The same source builds both variants. */
#if defined(NEXA_NSI_EMBED)
#define NEXA_NSI_JOIN_(a, b) a##b
#define NEXA_NSI_JOIN(a, b) NEXA_NSI_JOIN_(a, b)
#define nexa_nsi_v1 NEXA_NSI_JOIN(nexa_nsi_v1_, NEXA_NSI_EMBED)
#define NEXA_NSI_EXPORT
#elif defined(_WIN32)
#define NEXA_NSI_EXPORT __declspec(dllexport)
#elif defined(__GNUC__) || defined(__clang__)
#define NEXA_NSI_EXPORT __attribute__((visibility("default")))
#else
#define NEXA_NSI_EXPORT
#endif

/* ABI version 1. The exported symbol itself identifies the ABI version. */
enum nexa_nsi_operation {
    NEXA_NSI_MANIFEST = 0,
    NEXA_NSI_CALL = 1,
    NEXA_NSI_POLL_CALL = 2,
    NEXA_NSI_CANCEL = 3,
    NEXA_NSI_SUBSCRIBE = 4,
    NEXA_NSI_UNSUBSCRIBE = 5,
    NEXA_NSI_POLL_EVENT = 6,
    NEXA_NSI_SHUTDOWN = 7
};
enum nexa_nsi_status {
    NEXA_NSI_OK = 0,
    NEXA_NSI_PENDING = 1,
    NEXA_NSI_ERROR = -1
};

/* Inputs are borrowed for the duration of this call only. No NUL terminator
 * is promised. Empty spans must not be dereferenced. Output belongs to the
 * provider and stays valid until the next dispatch on this provider. The host
 * copies it before calling again; neither side frees the other's memory.
 *
 * MANIFEST: token 0, empty symbol/input. Return UTF-8 nsi-function, nsi-event and host-event
 * declaration rows in the Nexa contract grammar, separated by newlines.
 * CALL: request sequence, exact manifest row (UTF-8), typed NXBC value sequence.
 *       Return zero or one typed value, or PENDING only for asynchronous calls.
 * POLL_CALL: same request sequence/row, empty input. Return result or PENDING.
 * CANCEL: same request sequence/row, empty input. Idempotently discard work.
 * SUBSCRIBE: unique subscription token, exact event manifest row, empty input.
 * UNSUBSCRIBE: same subscription token/row, empty input. Stop delivery.
 * POLL_EVENT: same subscription token/row. Return one typed payload sequence
 *             (including empty payloads), or PENDING if no event is available.
 * SHUTDOWN: token 0, empty symbol/input. Cancel outstanding work, stop and join
 *           all provider threads, release resources. Must tolerate partial init.
 *
 * Control operations must return OK with empty output, or ERROR. For PENDING
 * and ERROR set output_len to zero. Call and subscription tokens are separate
 * namespaces and are not public function identifiers. The provider may execute
 * work on its own threads; dispatch is serialized by the host. No provider
 * thread may call back into the VM. Native code must not unwind across this ABI.
 */
NEXA_NSI_EXPORT int32_t nexa_nsi_v1(
    uint32_t operation, uint64_t token,
    const uint8_t *symbol, size_t symbol_len,
    const uint8_t *input, size_t input_len,
    const uint8_t **output, size_t *output_len);

#ifdef __cplusplus
}
#endif
#endif
