/* Headless NDI test provider: verify an initial button, click it, verify the
 * changed property and close the app. No platform graphics dependency. */
#include "nexa/ndi.h"
#include <string.h>

static const char manifest[] =
    "component 30005 button\n"
    "property 30005 30006 text string\n"
    "property 30005 30007 disabled bool\n"
    "event 30005 30008 click -\n";
static uint8_t message[33];
static uint8_t generation[8], node[8], event_id[16];
static int created, listening, before, sent, after, closed, cleared, rooted;
#ifdef NEXA_TEST_DELAYED_NSI
static unsigned idle_polls;
#endif
static uint64_t u64(const uint8_t *p) {
    uint64_t n = 0;
    int i;
    for (i = 7; i >= 0; --i) n = n << 8 | p[i];
    return n;
}
static int id(const uint8_t *p, unsigned value) {
    size_t i;
    for (i = 0; i < 16; ++i) {
        if (p[i] != (uint8_t)(value & 255)) return 0;
        value >>= 8;
    }
    return value == 0;
}
static int apply(const uint8_t *p, size_t len) {
    uint64_t count, i;
    if (len < 16) return 0;
    memcpy(generation, p, 8);
    count = u64(p + 8); p += 16; len -= 16;
    for (i = 0; i < count; ++i) {
        unsigned tag;
        size_t used;
        if (!len) return 0;
        tag = *p++; --len;
        switch (tag) {
        case 0:
            if (!closed || !after) return 0;
            cleared = 1; used = 0; break;
        case 1:
            if (len < 49 || created || !id(p + 8, 30005) || u64(p + 24) != UINT64_MAX) return 0;
            memcpy(node, p, 8); created = 1; used = 49; break;
        case 2:
            if (len < 25 || !created || memcmp(p, node, 8)) return 0;
            if (id(p + 8, 30006) && p[24] == 3) {
                uint64_t n;
                p += 25; len -= 25;
                if (!nexa_ndi_uint(&p, &len, &n) || n > len) return 0;
                used = (size_t)n;
                if (!sent && n == 6 && !memcmp(p, "before", 6)) before = 1;
                else if (sent && n == 5 && !memcmp(p, "after", 5)) after = 1;
                else return 0;
            } else if (id(p + 8, 30007) && p[24] == 2 && len >= 26 && p[25] <= 1) used = 26;
            else return 0;
            break;
        case 3:
            if (len < 24 || !created || memcmp(p, node, 8) || !id(p + 8, 30008)) return 0;
            memcpy(event_id, p + 8, 16); listening = 1; used = 24; break;
        default: return 0;
        }
        p += used; len -= used;
    }
    return len == 0;
}
int32_t nexa_ndi_v1(uint32_t op, const uint8_t *input, size_t len,
                    const uint8_t **output, size_t *output_len) {
    *output = NULL; *output_len = 0;
    switch (op) {
    case NEXA_NDI_MANIFEST:
        if (len) return NEXA_NDI_ERROR;
        *output = (const uint8_t *)manifest; *output_len = sizeof(manifest) - 1; return NEXA_NDI_OK;
    case NEXA_NDI_APPLY: return apply(input, len) ? NEXA_NDI_OK : NEXA_NDI_ERROR;
    case NEXA_NDI_ROOTS:
        if (len < 8 || memcmp(input, generation, 8)) return NEXA_NDI_ERROR;
        if (cleared) return len == 8 ? NEXA_NDI_OK : NEXA_NDI_ERROR;
        if (len != 24 || memcmp(input + 8, "\0\0\0\0\0\0\0\0", 8) || memcmp(input + 16, node, 8)) return NEXA_NDI_ERROR;
        rooted = 1; return NEXA_NDI_OK;
    case NEXA_NDI_POLL:
        if (len || !created || !listening || !before || !rooted) return NEXA_NDI_ERROR;
        if (!sent) {
            message[0] = NEXA_NDI_EVENT; memcpy(message + 1, generation, 8);
            memcpy(message + 9, node, 8); memcpy(message + 17, event_id, 16);
            *output = message; *output_len = sizeof(message); sent = 1; return NEXA_NDI_OK;
        }
        #ifdef NEXA_TEST_DELAYED_NSI
        /* Require the UI loop to poll while the NSI continuation is pending. */
        if (!after && idle_polls < 100) { ++idle_polls; return NEXA_NDI_IDLE; }
        if (after && !idle_polls) return NEXA_NDI_ERROR;
#endif
        if (after && !closed) { message[0] = NEXA_NDI_CLOSE; *output = message; *output_len = 1; closed = 1; return NEXA_NDI_OK; }
        /* Fail rather than hang a regression test when the event did not update. */
        return NEXA_NDI_ERROR;
    case NEXA_NDI_SHUTDOWN:
        if (len) return NEXA_NDI_ERROR;
        created = listening = before = sent = after = closed = cleared = rooted = 0;
#ifdef NEXA_TEST_DELAYED_NSI
        idle_polls = 0;
#endif
        return NEXA_NDI_OK;
    default: return NEXA_NDI_ERROR;
    }
}
