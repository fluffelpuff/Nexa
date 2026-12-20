#include "bridge.h"
#include "_cgo_export.h"

static int function(void *user, const nexa_value *args, size_t count, nexa_reply *reply) {
    return nexaGoFunction((uintptr_t)user, (nexa_value *)args, count, reply);
}

static void output(void *user, const char *text, size_t length) {
    nexaGoOutput((uintptr_t)user, (char *)text, length);
}

static void patch(void *user, const nexa_patch *change) {
    nexaGoPatch((uintptr_t)user, (nexa_patch *)change);
}

int nexaGoProvide(nexa_vm *vm, const char *name, uintptr_t handle) {
    return nexa_provide_function(vm, name, function, (void *)handle);
}

int nexaGoOnOutput(nexa_vm *vm, uintptr_t handle) {
    return nexa_on_output(vm, output, (void *)handle);
}

int nexaGoOnPatch(nexa_vm *vm, uintptr_t handle) {
    return nexa_on_patch(vm, patch, (void *)handle);
}
