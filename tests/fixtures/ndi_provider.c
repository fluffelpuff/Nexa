/* Headless NDI test provider: verify an initial button, click it, verify the
 * changed property and close the app. No platform graphics dependency. */
#include "nexa/ndi.h"
#include <string.h>

static const char manifest[] =
    "component 30005 button\n"
    "property 30005 30006 text string\n"
    "property 30005 30007 disabled bool\n"
    "event 30005 30008 click -\n";
static uint8_t message[27];
static uint8_t generation[8], node[2], event_id[16];
static int created, listening, before, sent, after, closed, cleared, rooted;
#ifdef NEXA_TEST_DELAYED_NSI
static unsigned idle_polls;
#endif
static unsigned short u16(const uint8_t *p) { return (unsigned short)(p[0] | ((unsigned)p[1] << 8)); }
static int id(const uint8_t *p, unsigned value) {
    size_t i;
    for (i = 0; i < 16; ++i) {
        if (p[i] != (uint8_t)(value & 255)) return 0;
        value >>= 8;
    }
    return value == 0;
}
static int apply(const uint8_t *p, size_t len) {
    unsigned count, i;
    if (len < 10) return 0;
    memcpy(generation, p, 8);
    count = u16(p + 8); p += 10; len -= 10;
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
            if (len < 37 || created || !id(p + 2, 30005) || u16(p + 18) != 65535) return 0;
            memcpy(node, p, 2); created = 1; used = 37; break;
        case 2:
            if (len < 19 || !created || memcmp(p, node, 2)) return 0;
            if (id(p + 2, 30006) && p[18] == 3) {
                unsigned n;
                if (len < 21) return 0;
                n = u16(p + 19); used = 21u + n;
                if (len < used) return 0;
                if (!sent && n == 6 && !memcmp(p + 21, "before", 6)) before = 1;
                else if (sent && n == 5 && !memcmp(p + 21, "after", 5)) after = 1;
                else return 0;
            } else if (id(p + 2, 30007) && p[18] == 2 && len >= 20 && p[19] <= 1) used = 20;
            else return 0;
            break;
        case 3:
            if (len < 18 || !created || memcmp(p, node, 2) || !id(p + 2, 30008)) return 0;
            memcpy(event_id, p + 2, 16); listening = 1; used = 18; break;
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
        if (len != 18 || memcmp(input + 8, "\0\0\0\0\0\0\0\0", 8) || memcmp(input + 16, node, 2)) return NEXA_NDI_ERROR;
        rooted = 1; return NEXA_NDI_OK;
    case NEXA_NDI_POLL:
        if (len || !created || !listening || !before || !rooted) return NEXA_NDI_ERROR;
        if (!sent) {
            message[0] = NEXA_NDI_EVENT; memcpy(message + 1, generation, 8);
            memcpy(message + 9, node, 2); memcpy(message + 11, event_id, 16);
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
