// Native memory for the WasmGC build's runtime classes (java.nio's buffers). Not std: a support
// file, compiled at src/$wasm/$native.ts. The front end turns each call of these into wasm
// instructions on native memory (the runtime's WebAssembly.Memory, the module's memory 0, where
// sun.misc.Unsafe and JNI addresses point), or into the glue's allocator; there is no JavaScript.
// Addresses are byte offsets in that memory; wasm is little-endian.

import type { double, float, int, long } from '../std/jvm';

export declare function load_i8(address: int): int;
export declare function load_u8(address: int): int;
export declare function load_i16(address: int): int;
export declare function load_u16(address: int): int;
export declare function load_i32(address: int): int;
export declare function load_i64(address: int): long;
export declare function load_f32(address: int): float;
export declare function load_f64(address: int): double;
export declare function store_i8(address: int, value: int): void;
export declare function store_i16(address: int, value: int): void;
export declare function store_i32(address: int, value: int): void;
export declare function store_i64(address: int, value: long): void;
export declare function store_f32(address: int, value: float): void;
export declare function store_f64(address: int, value: double): void;
/** memory.copy within native memory (overlap allowed). */
export declare function copy_native(dst: int, src: int, length: int): void;
/** WasmGC array.copy within one element type (overlap allowed). */
export declare function copy_array_i8(dst: Int8Array, dstOffset: int, src: Int8Array, srcOffset: int, length: int): void;
export declare function copy_array_i16(dst: Int16Array, dstOffset: int, src: Int16Array, srcOffset: int, length: int): void;
export declare function copy_array_i32(dst: Int32Array, dstOffset: int, src: Int32Array, srcOffset: int, length: int): void;
export declare function copy_array_f32(dst: Float32Array, dstOffset: int, src: Float32Array, srcOffset: int, length: int): void;
/** A zeroed block of `size` bytes (natives/memory's allocator), its address. */
export declare function alloc_native(size: int): int;
export declare function free_native(address: int): void;
/** The current thread's fiber (the env.fiber global), given an id on first use. */
export declare function current_fiber(): double;
// The module's monitors ($monitor.ts): each wait may suspend the calling thread.
/** The scheduler's time-slice checkpoint (it may let other threads and the browser run first). */
export declare function monitor_checkpoint(fiber: double): void;
/** Waits until `target`'s monitor is released (monitor_release). */
export declare function monitor_block(target: unknown): void;
/** Wakes a thread waiting in monitor_block for `target`. */
export declare function monitor_release(target: unknown): void;
/** java.lang.Object.wait on `target` (the runtime's, which notify and notifyAll wake). */
export declare function monitor_wait(target: unknown, timeout: long, fiber: double): void;
/** How much of what is held only softly to let go now (0 to 1): the JS heap's pressure. */
export declare function memory_pressure(): double;
export declare function float_bits(value: float): int;
export declare function bits_float(bits: int): float;
export declare function double_bits(value: double): long;
export declare function bits_double(bits: long): double;
