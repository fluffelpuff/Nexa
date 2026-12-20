/* Test provider with an independent linear memory and the WASM v1 byte ABI. */
#include <stdint.h>
#ifdef NSI_TEST_IMPORTS
__attribute__((import_module("nexa_nsi"), import_name("clock_unix_ms"))) extern int64_t clock_unix_ms(void);
__attribute__((import_module("nexa_nsi"), import_name("random_u32"))) extern uint32_t random_u32(void);
#endif
#define EXPORT(name) __attribute__((export_name(name)))
#ifdef NSI_TEST_IMPORTS
EXPORT("test_clock") int64_t test_clock(void) { return clock_unix_ms(); }
EXPORT("test_random") uint32_t test_random(void) { return random_u32(); }
#endif
#ifdef NSI_TEST_UNKNOWN_IMPORT
__attribute__((import_module("nexa_nsi"), import_name("unknown"))) extern uint32_t unknown(void);
EXPORT("test_unknown") uint32_t test_unknown(void) { return unknown(); }
#endif
#define ECHO "nsi-function 0x0001 0x0002 Echo 1.0 sync int int"
#define LATER "nsi-function 0x0001 0x0002 Later 1.0 async int int"
#define READY "nsi-event 0x0001 0x0002 Ready 1.0 int"
#define HOST_READY "host-event 90001 demo Ready int"
static const char manifest[] = ECHO "\n" LATER "\n" READY "\n" HOST_READY "\n";
static uint8_t input[1024], result[9], deferred[9];
static const uint8_t event_value[9] = {1, 42, 0, 0, 0, 0, 0, 0, 0};
static const uint8_t host_event_value[9] = {1, 43, 0, 0, 0, 0, 0, 0, 0};
static uint32_t input_size, output_size, event_sent;
static int host_subscription;
static const uint8_t *output;
static uint64_t pending, subscription;
static int row_is(uint32_t len, const char *row) {
    uint32_t i = 0;
    for (; i < len && row[i]; ++i) if (input[i] != (uint8_t)row[i]) return 0;
    return i == len && !row[i];
}
EXPORT("nsi_input_size") uint32_t set_size(uint32_t n) {
    if (n > sizeof(input)) return 1;
    input_size = n; return 0;
}
EXPORT("nsi_input_byte") uint32_t set_byte(uint32_t i, uint32_t b) {
    if (i >= input_size || b > 255) return 1;
    input[i] = (uint8_t)b; return 0;
}
EXPORT("nsi_output_size") uint32_t get_size(void) { return output_size; }
EXPORT("nsi_output_byte") uint32_t get_byte(uint32_t i) { return i < output_size ? output[i] : 256; }
EXPORT("nexa_nsi_wasm_v1") int32_t dispatch(uint32_t operation, uint64_t token, uint32_t symbol_len) {
    output = 0; output_size = 0;
    if (symbol_len > input_size) return -1;
    switch (operation) {
        case 0:
#ifdef NSI_TEST_MANIFEST_ERROR
            return -1;
#else
            output = (const uint8_t *)manifest; output_size = sizeof(manifest)-1; return 0;
#endif
        case 1:
            if (!token || input_size-symbol_len != 9 || input[symbol_len] != 1) return -1;
            if (row_is(symbol_len, ECHO)) {
#ifdef NSI_TEST_IMPORTS
                if (clock_unix_ms() <= 0) return -1;
                /* Exercise the approved randomness import without changing Echo. */
                (void)random_u32();
#endif
                for (uint32_t i=0; i<9; ++i) result[i] = input[symbol_len+i];
                output = result; output_size = 9; return 0;
            }
            if (row_is(symbol_len, LATER) && !pending) {
                for (uint32_t i=0; i<9; ++i) deferred[i] = input[symbol_len+i];
                pending = token; return 1;
            }
            return -1;
        case 2:
            if (!token || pending != token || !row_is(symbol_len, LATER)) return -1;
            pending = 0; output = deferred; output_size = 9; return 0;
        case 3: if (pending == token) pending = 0; return 0;
        case 4:
            if (!token || subscription || (!row_is(symbol_len, READY) && !row_is(symbol_len, HOST_READY))) return -1;
            subscription = token; host_subscription = row_is(symbol_len, HOST_READY); event_sent = 0; return 0;
        case 5: if (subscription == token && row_is(symbol_len, host_subscription ? HOST_READY : READY)) subscription = 0; return 0;
        case 6:
            if (!token || subscription != token || !row_is(symbol_len, host_subscription ? HOST_READY : READY)) return -1;
            if (event_sent) return 1;
            event_sent = 1; output = host_subscription ? host_event_value : event_value; output_size = 9; return 0;
        case 7:
            if (token || input_size || symbol_len) return -1;
#ifdef NSI_TEST_SHUTDOWN_ERROR
            return -1;
#elif defined(NSI_TEST_SHUTDOWN_PENDING)
            return 1;
#elif defined(NSI_TEST_SHUTDOWN_OUTPUT)
            output = event_value; output_size = 9; return 0;
#else
#ifdef NSI_TEST_SHUTDOWN_ACTIVE
            if (!pending || !subscription) return -1;
#endif
            pending = subscription = 0; return 0;
#endif
        default: return -1;
    }
}
