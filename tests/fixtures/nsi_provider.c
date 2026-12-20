/* Test-only native provider. Typed int values use tag 1 and eight LE bytes. */
#include "nexa/nsi.h"
#include <string.h>

#define ECHO "nsi-function 0x0001 0x0002 Echo 1.0 sync int int"
#define LATER "nsi-function 0x0001 0x0002 Later 1.0 async int int"
#define READY "nsi-event 0x0001 0x0002 Ready 1.0 int"
#define HOST_READY "host-event 90001 demo Ready int"
static const char manifest[] = ECHO "\n" LATER "\n" READY "\n" HOST_READY "\n";
static uint8_t result[9], deferred[9];
static const uint8_t event_value[9] = {1, 42, 0, 0, 0, 0, 0, 0, 0};
static const uint8_t host_event_value[9] = {1, 43, 0, 0, 0, 0, 0, 0, 0};
static uint64_t pending, subscription;
static int event_sent, host_subscription;
#ifdef NEXA_TEST_DELAYED_NSI
static int poll_wait;
#endif

static int row_is(const uint8_t *symbol, size_t len, const char *row) {
    return len == strlen(row) && memcmp(symbol, row, len) == 0;
}
NEXA_NSI_EXPORT int32_t nexa_nsi_v1(uint32_t operation, uint64_t token,
        const uint8_t *symbol, size_t symbol_len, const uint8_t *input,
        size_t input_len, const uint8_t **output, size_t *output_len) {
    *output = NULL;
    *output_len = 0;
    switch (operation) {
        case NEXA_NSI_MANIFEST:
            *output = (const uint8_t *)manifest; *output_len = sizeof(manifest)-1; return NEXA_NSI_OK;
        case NEXA_NSI_CALL:
            if (!token || input_len != 9 || input[0] != 1) return NEXA_NSI_ERROR;
            if (row_is(symbol, symbol_len, ECHO)) {
                memcpy(result, input, 9); *output = result; *output_len = 9; return NEXA_NSI_OK;
            }
            if (row_is(symbol, symbol_len, LATER) && !pending) {
                memcpy(deferred, input, 9); pending = token;
#ifdef NEXA_TEST_DELAYED_NSI
                poll_wait = 1;
#endif
                return NEXA_NSI_PENDING;
            }
            return NEXA_NSI_ERROR;
        case NEXA_NSI_POLL_CALL:
            if (!token || token != pending || !row_is(symbol, symbol_len, LATER)) return NEXA_NSI_ERROR;
            #ifdef NEXA_TEST_DELAYED_NSI
            if (poll_wait) { poll_wait = 0; return NEXA_NSI_PENDING; }
#endif
            pending = 0; *output = deferred; *output_len = 9; return NEXA_NSI_OK;
        case NEXA_NSI_CANCEL:
            if (pending == token) pending = 0;
            return NEXA_NSI_OK;
        case NEXA_NSI_SUBSCRIBE:
            if (!token || subscription || (!row_is(symbol, symbol_len, READY) && !row_is(symbol, symbol_len, HOST_READY))) return NEXA_NSI_ERROR;
            subscription = token; host_subscription = row_is(symbol, symbol_len, HOST_READY); event_sent = 0; return NEXA_NSI_OK;
        case NEXA_NSI_UNSUBSCRIBE:
            if (subscription == token && row_is(symbol, symbol_len, host_subscription ? HOST_READY : READY)) subscription = 0;
            return NEXA_NSI_OK;
        case NEXA_NSI_POLL_EVENT:
            if (!token || token != subscription || !row_is(symbol, symbol_len, host_subscription ? HOST_READY : READY)) return NEXA_NSI_ERROR;
            if (event_sent) return NEXA_NSI_PENDING;
            event_sent = 1; *output = host_subscription ? host_event_value : event_value; *output_len = 9; return NEXA_NSI_OK;
        case NEXA_NSI_SHUTDOWN:
            pending = subscription = 0; return NEXA_NSI_OK;
        default: return NEXA_NSI_ERROR;
    }
}
