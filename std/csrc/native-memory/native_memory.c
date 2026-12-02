/*
 * malloc and friends over the client's native memory allocator (natives/memory.ts). Defining them
 * here keeps wasi-libc's own malloc, which would grow the shared memory behind the allocator's
 * back, out of the link.
 */

#include <errno.h>
#include <stdlib.h>
#include <string.h>

#include "native_memory.h"

#define HOST(name) __attribute__((import_module("lazarus_native"), import_name(#name)))

/* A zeroed, 16-byte aligned block (0 when there is no room). */
HOST(allocate) extern uint32_t host_allocate(uint32_t size);
HOST(release) extern void host_release(uint32_t address);
/* The size of the block starting at `address`, or -1. */
HOST(size_at) extern int32_t host_size_at(uint32_t address);
HOST(owns) extern int32_t host_owns(uint32_t address, uint32_t length);

int native_owns(uint32_t address, uint32_t length) {
    return host_owns(address, length);
}

void *malloc(size_t size) {
    void *p = (void *) (uintptr_t) host_allocate((uint32_t) size);
    if (p == NULL) {
        errno = ENOMEM;
    }
    return p;
}

void free(void *p) {
    if (p != NULL) {
        host_release((uint32_t) (uintptr_t) p);
    }
}

void *calloc(size_t count, size_t size) {
    if (size != 0 && count > SIZE_MAX / size) {
        errno = ENOMEM;
        return NULL;
    }
    return malloc(count * size); /* blocks come zeroed */
}

void *realloc(void *p, size_t size) {
    if (p == NULL) {
        return malloc(size);
    }
    if (size == 0) {
        free(p);
        return NULL;
    }
    int32_t old = host_size_at((uint32_t) (uintptr_t) p);
    void *grown = malloc(size);
    if (grown != NULL && old > 0) {
        memcpy(grown, p, (size_t) old < size ? (size_t) old : size);
    }
    if (grown != NULL) {
        free(p);
    }
    return grown;
}

int posix_memalign(void **out, size_t alignment, size_t size) {
    if (alignment > 16) {
        return EINVAL;
    }
    void *p = malloc(size);
    if (p == NULL) {
        return ENOMEM;
    }
    *out = p;
    return 0;
}

void *aligned_alloc(size_t alignment, size_t size) {
    void *p = NULL;
    return posix_memalign(&p, alignment, size) == 0 ? p : NULL;
}
