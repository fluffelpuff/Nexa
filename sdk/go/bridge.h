#include <stdint.h>
#include <stdlib.h>

#include <nexa/nexa.h>

/* The callbacks take a cgo.Handle where C expects a user pointer. */
int nexaGoProvide(nexa_vm *vm, const char *name, uintptr_t handle);
int nexaGoOnOutput(nexa_vm *vm, uintptr_t handle);
int nexaGoOnPatch(nexa_vm *vm, uintptr_t handle);
