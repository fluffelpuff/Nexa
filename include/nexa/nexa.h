#ifndef NEXA_H
#define NEXA_H

/**
 * C interface to the NexaVM.
 *
 * Build the library with `cargo build --profile capi -p nexa-capi`; it is written
 * to target/capi as libnexa_c (.so, .dylib, nexa_c.dll, and a static archive).
 *
 * Order of use:
 *   1. nexa_new, nexa_load, and nexa_add_library for each library.
 *   2. nexa_provide_function, nexa_provide_event, nexa_provide_component for
 *      what the program declares; nexa_requirements lists it.
 *   3. nexa_on_patch if the program shows a view.
 *   4. nexa_link.
 *   5. nexa_call, nexa_emit, nexa_mount, nexa_dispatch, nexa_advance_time.
 *   6. nexa_free.
 *
 * Every function that returns int returns a status. After NEXA_FAILED,
 * nexa_error describes the failure. An instance may move between threads but is
 * used by one caller at a time: a call made while another one runs, also from a
 * callback, returns NEXA_BUSY and does nothing. Callbacks must return normally;
 * no C++ exception or longjmp may leave them.
 */

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/** Changes when a function or structure below changes incompatibly. */
#define NEXA_API_VERSION 1u

enum nexa_status {
    NEXA_OK = 0,
    NEXA_FAILED = 1,
    NEXA_BUSY = 2,
    /** An internal error; the instance only accepts nexa_error and nexa_free. */
    NEXA_PANICKED = 3
};

enum nexa_kind {
    NEXA_VOID = 0,
    NEXA_INT = 1,
    NEXA_BYTE = 2,
    NEXA_BOOL = 3,
    NEXA_FLOAT = 4,
    NEXA_STRING = 5,
    NEXA_ERROR = 6
};

/**
 * One value. int, byte and bool use `integer`, float uses `number`, string and
 * error use `text` and `length` (UTF-8 bytes; an error without a message has a
 * null `text`). Strings handed out by the library are also NUL-terminated.
 * Arrays, structs, maps and other composite types are not carried; linking a
 * program that exchanges them with the host fails.
 */
typedef struct nexa_value {
    int kind;
    int64_t integer;
    double number;
    const char *text;
    size_t length;
} nexa_value;

enum nexa_patch_kind {
    NEXA_CREATE = 0,
    NEXA_SET = 1,
    NEXA_LISTEN = 2,
    NEXA_UNLISTEN = 3,
    NEXA_REMOVE = 4,
    NEXA_MOVE = 5,
    NEXA_CLEAR = 6
};

/** One change of the view. Pointers are valid during the callback only. */
typedef struct nexa_patch {
    int kind;
    uint64_t node;
    /** NEXA_CREATE: the parent node, or -1 for a root. */
    int64_t parent;
    /** NEXA_MOVE: the new position among the siblings. */
    uint64_t index;
    /** NEXA_CREATE: the content must not be logged or captured. */
    int sensitive;
    /** NEXA_CREATE: the component name. */
    const char *component;
    /** SET: property; LISTEN, UNLISTEN: event; CREATE: slot of the parent or null. */
    const char *name;
    /** NEXA_SET: the new property value. */
    nexa_value value;
} nexa_patch;

typedef struct nexa_vm nexa_vm;
typedef struct nexa_reply nexa_reply;

/**
 * A host function. `args` are valid during the call. Hand back a result of the
 * declared type with nexa_return and return 0. Return anything else to fail the
 * program's call; a string passed to nexa_return then becomes the message.
 */
typedef int (*nexa_function)(void *user, const nexa_value *args, size_t count,
                             nexa_reply *reply);
/** Text written by the program; `text` holds `length` bytes of UTF-8. */
typedef void (*nexa_output)(void *user, const char *text, size_t length);
typedef void (*nexa_patch_sink)(void *user, const nexa_patch *patch);

uint32_t nexa_api_version(void);
/** A new instance, or null if it cannot be created. */
nexa_vm *nexa_new(void);
/** Releases an instance; null is allowed. */
int nexa_free(nexa_vm *vm);
/** Message of the last failure, valid until the next call on the instance. */
const char *nexa_error(nexa_vm *vm);

/** Copies the compiled program (.nxb). */
int nexa_load(nexa_vm *vm, const uint8_t *data, size_t length);
/** Copies a compiled library (.nxdynlb) under its import path. */
int nexa_add_library(nexa_vm *vm, const char *path, const uint8_t *data, size_t length);
/**
 * What the loaded program needs, one per line: "function alias::name",
 * "event alias::name" or "component name". Valid until the next call that
 * returns a listing.
 */
int nexa_requirements(nexa_vm *vm, const char **listing);

int nexa_provide_function(nexa_vm *vm, const char *name, nexa_function function, void *user);
int nexa_provide_event(nexa_vm *vm, const char *name);
/** Properties, events and slots are those the program declares for the name. */
int nexa_provide_component(nexa_vm *vm, const char *name);
/** Lets a library use a host function: "library/path=alias::name". */
int nexa_grant(nexa_vm *vm, const char *grant);
/** Without a sink, program text goes to standard output. There is no text input. */
int nexa_on_output(nexa_vm *vm, nexa_output function, void *user);
/** Receives view changes. Must be set before nexa_link to show a view. */
int nexa_on_patch(nexa_vm *vm, nexa_patch_sink function, void *user);
/**
 * Optional, before nexa_link. Logical byte budgets for program state and for one
 * task, and the number of instruction quanta one execution may use before it is
 * stopped. Zero means unlimited.
 */
int nexa_set_limits(nexa_vm *vm, size_t state_bytes, size_t task_bytes, uint32_t max_quanta);
/**
 * Optional, before nexa_requirements and nexa_link. Logical bytes each of them may use to
 * read the program and its libraries. Zero means unlimited.
 */
int nexa_set_load_budget(nexa_vm *vm, uint64_t bytes);

/**
 * Optional, before nexa_link. What the program reads with the package `args`:
 * `program` at index 0, then the arguments. Without it, index 0 is an empty string.
 */
int nexa_set_arguments(nexa_vm *vm, const char *program, const char *const *arguments,
                       size_t count);
/**
 * Optional, before nexa_link. Sets one variable the program reads with the package
 * `env`. The program never sees the environment of the host process.
 */
int nexa_set_environment(nexa_vm *vm, const char *name, const char *value);

/** Checks the program against what was provided. */
int nexa_link(nexa_vm *vm);

/**
 * Calls an exported function and runs it to completion. `result` may be null;
 * a string result is valid until the next nexa_call.
 */
int nexa_call(nexa_vm *vm, const char *function, const nexa_value *args, size_t count,
              nexa_value *result);
/** Queues a host event; nexa_run_pending runs the handlers. */
int nexa_emit(nexa_vm *vm, const char *event, const nexa_value *args, size_t count);
/** Runs queued handlers, tasks and due timers until nothing is ready. */
int nexa_run_pending(nexa_vm *vm);
/**
 * Tells the VM that time passed, then runs what became due. Timers exist in NX#
 * programs; this fails unless the program is mounted.
 */
int nexa_advance_time(nexa_vm *vm, uint32_t milliseconds);

/** Shows the program's view and hands its patches to the sink. */
int nexa_mount(nexa_vm *vm);
int nexa_unmount(nexa_vm *vm);
/** A component event of a node, such as "click". */
int nexa_dispatch(nexa_vm *vm, uint64_t node, const char *event, const nexa_value *args,
                  size_t count);

/** Inside a host function: copies the result, or the message of a failure. */
void nexa_return(nexa_reply *reply, const nexa_value *value);

#ifdef __cplusplus
}
#endif
#endif
