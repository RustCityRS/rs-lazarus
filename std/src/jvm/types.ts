// Java's primitive types, as `lazarus decompile --java-types` prints them. Each is an alias of the
// JavaScript type that holds the value, so they change nothing at run time; the WasmGC compiler
// reads them to choose i32, i64, f32 or f64. `boolean` is TypeScript's own.
export type int = number;
export type short = number;
export type byte = number;
export type char = number;
export type float = number;
export type double = number;
export type long = bigint;
