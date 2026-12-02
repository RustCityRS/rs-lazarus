/*
 * The client's native memory (runtime/src/natives/memory.ts), for a library compiled to WebAssembly
 * that imports it as `env.memory`: addresses the client hands over as Java longs are pointers into
 * it. native_memory.c routes the C library's malloc to the same allocator, so the library's own
 * allocations and the client's blocks never overlap.
 */

#ifndef LAZARUS_NATIVE_MEMORY_H
#define LAZARUS_NATIVE_MEMORY_H

#include <stddef.h>
#include <stdint.h>

/* Whether [address, address + length) lies inside one block of native memory. */
int native_owns(uint32_t address, uint32_t length);

#endif
