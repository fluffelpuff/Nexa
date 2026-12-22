/**
 * Runs sdk/angular/example/Counter.nxsh from C: provides its components, one
 * function and one event, mounts the view, clicks and emits.
 *
 *   nexac compile --out app.nxb sdk/angular/example/Counter.nxsh
 *   cargo build --profile capi -p nexa-capi
 *   cc -Iinclude crates/nexa-capi/examples/embed.c -Ltarget/capi -lnexa_c -o embed
 *   LD_LIBRARY_PATH=target/capi ./embed app.nxb
 */
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <nexa/nexa.h>

#define CHECK(call)                                                             \
    do {                                                                        \
        int status = (call);                                                    \
        if (status != NEXA_OK) {                                                \
            fprintf(stderr, "%s: status %d: %s\n", #call, status, nexa_error(vm)); \
            exit(1);                                                            \
        }                                                                       \
    } while (0)

/** The buttons of the view in creation order, as a real host would keep widgets. */
static uint32_t buttons[8];
static size_t button_count;

static void on_patch(void *user, const nexa_patch *patch) {
    (void)user;
    switch (patch->kind) {
    case NEXA_CREATE:
        printf("create %" PRIu64 " %s\n", patch->node, patch->component);
        if (strcmp(patch->component, "button") == 0 && button_count < 8)
            buttons[button_count++] = patch->node;
        break;
    case NEXA_SET:
        printf("set %" PRIu64 " %s = %.*s\n", patch->node, patch->name,
               (int)patch->value.length, patch->value.text);
        break;
    case NEXA_REMOVE:
        printf("remove %" PRIu64 "\n", patch->node);
        break;
    default:
        break;
    }
}

static int double_it(void *user, const nexa_value *args, size_t count, nexa_reply *reply) {
    (void)user;
    if (count != 1 || args[0].kind != NEXA_INT)
        return 1;
    nexa_value result = {0};
    result.kind = NEXA_INT;
    result.integer = args[0].integer * 2;
    nexa_return(reply, &result);
    return 0;
}

static uint8_t *read_file(const char *path, size_t *length) {
    FILE *file = fopen(path, "rb");
    if (!file) {
        perror(path);
        exit(1);
    }
    fseek(file, 0, SEEK_END);
    *length = (size_t)ftell(file);
    rewind(file);
    uint8_t *data = malloc(*length);
    if (!data || fread(data, 1, *length, file) != *length) {
        perror(path);
        exit(1);
    }
    fclose(file);
    return data;
}

int main(int argc, char **argv) {
    if (argc != 2) {
        fprintf(stderr, "usage: embed app.nxb\n");
        return 1;
    }
    size_t length;
    uint8_t *data = read_file(argv[1], &length);
    nexa_vm *vm = nexa_new();
    if (!vm)
        return 1;
    CHECK(nexa_load(vm, data, length));
    free(data);

    const char *listing;
    CHECK(nexa_requirements(vm, &listing));
    printf("needs:\n%s\n", listing);

    CHECK(nexa_provide_component(vm, "panel"));
    CHECK(nexa_provide_component(vm, "text"));
    CHECK(nexa_provide_component(vm, "button"));
    CHECK(nexa_provide_event(vm, "app::Add"));
    CHECK(nexa_on_patch(vm, on_patch, NULL));

    /* Linking fails while something the program needs is missing. */
    if (nexa_link(vm) != NEXA_FAILED)
        return 1;
    printf("refused: %s\n", nexa_error(vm));
    CHECK(nexa_provide_function(vm, "app::Double", double_it, NULL));
    CHECK(nexa_link(vm));

    CHECK(nexa_mount(vm));
    CHECK(nexa_advance_time(vm, 1));
    if (button_count != 2)
        return 1;
    printf("-- click add\n");
    CHECK(nexa_dispatch(vm, buttons[0], "click", NULL, 0));
    printf("-- click double\n");
    CHECK(nexa_dispatch(vm, buttons[1], "click", NULL, 0));
    printf("-- emit app::Add(10)\n");
    nexa_value ten = {0};
    ten.kind = NEXA_INT;
    ten.integer = 10;
    CHECK(nexa_emit(vm, "app::Add", &ten, 1));
    CHECK(nexa_run_pending(vm));
    CHECK(nexa_unmount(vm));
    CHECK(nexa_free(vm));
    return 0;
}
