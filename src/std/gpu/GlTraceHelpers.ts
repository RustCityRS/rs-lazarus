// Copied by rs-lazarus from its std/src/gpu/GlTraceHelpers.ts into the RuneScape 2 (rev 521) client
// (built 2008-11-07), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { sha256 } from '../jvm/sha256';
export { javaUtf8Bytes } from '../jvm/utf8';

export function hex8(u32: number): string {
    return (u32 >>> 0).toString(16).padStart(8, '0');
}

const f32 = new Float32Array(1);
const f32u = new Uint32Array(f32.buffer);

// binary32 bits of a number that is already a binary32 value (NaN gives the canonical 7fc00000)
export function floatBits(value: number): number {
    f32[0] = value;
    return f32u[0];
}

export function bitsToFloat(bits: number): number {
    f32u[0] = bits >>> 0;
    return f32[0];
}

export function sha256Hex(data: Uint8Array): string {
    return Array.from(sha256(data), b => (b & 255).toString(16).padStart(2, '0')).join('');
}
