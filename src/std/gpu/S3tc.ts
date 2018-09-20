// Copied by rs-lazarus from its std/src/gpu/S3tc.ts into the RuneScape 3 (rev 899) client (built
// 2018-09-20), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GLX as E } from './GlEnums';

// EXT_texture_compression_s3tc, "Decoding S3TC Images". WebGPU adapters without BC texture
// support can use the same decoded texels and mip chains as adapters that support BC textures.

// EXT_texture_compression_s3tc: 4x4 blocks, including partial blocks along the image edges.
export function s3tcBlockBytes(format: number): number {
    switch (format) {
        case E.GL_COMPRESSED_RGB_S3TC_DXT1_EXT:
        case E.GL_COMPRESSED_RGBA_S3TC_DXT1_EXT: return 8;
        case E.GL_COMPRESSED_RGBA_S3TC_DXT3_EXT:
        case E.GL_COMPRESSED_RGBA_S3TC_DXT5_EXT: return 16;
        default: return 0;
    }
}

// EXT_texture_compression_s3tc, DXT1 RGB endpoints in little-endian 5:6:5 format.
function color565(value: number, palette: Uint8Array, at: number): void {
    const r = value >>> 11, g = (value >>> 5) & 63, b = value & 31;
    palette[at] = (r << 3) | (r >>> 2);
    palette[at + 1] = (g << 2) | (g >>> 4);
    palette[at + 2] = (b << 3) | (b >>> 2);
    palette[at + 3] = 255;
}

// EXT_texture_compression_s3tc, DXT1 color, DXT3 explicit alpha and DXT5 interpolated alpha.
export function decodeS3tc(format: number, width: number, height: number, source: Uint8Array): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(width * height * 4);
    const palette = new Uint8Array(16), alpha = new Uint8Array(8);
    const view = new DataView(source.buffer, source.byteOffset, source.byteLength);
    const block = s3tcBlockBytes(format);
    let at = 0;
    for (let y = 0; y < height; y += 4) {
        for (let x = 0; x < width; x += 4, at += block) {
            const color = at + block - 8;
            const c0 = view.getUint16(color, true), c1 = view.getUint16(color + 2, true);
            color565(c0, palette, 0);
            color565(c1, palette, 4);
            const fourColors = block === 16 || c0 > c1;
            for (let c = 0; c < 3; c++) {
                const a = palette[c], b = palette[4 + c];
                palette[8 + c] = fourColors ? (2 * a + b) / 3 : (a + b) / 2;
                palette[12 + c] = fourColors ? (a + 2 * b) / 3 : 0;
            }
            palette[11] = 255;
            palette[15] = fourColors || format === E.GL_COMPRESSED_RGB_S3TC_DXT1_EXT ? 255 : 0;
            const selectors = view.getUint32(color + 4, true);
            if (format === E.GL_COMPRESSED_RGBA_S3TC_DXT5_EXT) {
                alpha[0] = source[at];
                alpha[1] = source[at + 1];
                const n = alpha[0] > alpha[1] ? 7 : 5;
                for (let i = 1; i < n; i++) alpha[i + 1] = ((n - i) * alpha[0] + i * alpha[1]) / n;
                if (n === 5) { alpha[6] = 0; alpha[7] = 255; }
            }
            for (let row = 0; row < 4 && y + row < height; row++) {
                for (let col = 0; col < 4 && x + col < width; col++) {
                    const texel = row * 4 + col, idx = ((selectors >>> (texel * 2)) & 3) * 4;
                    const dst = ((y + row) * width + x + col) * 4;
                    out[dst] = palette[idx];
                    out[dst + 1] = palette[idx + 1];
                    out[dst + 2] = palette[idx + 2];
                    let a = palette[idx + 3];
                    if (format === E.GL_COMPRESSED_RGBA_S3TC_DXT3_EXT) {
                        a = ((source[at + (texel >> 1)] >>> ((texel & 1) * 4)) & 15) * 17;
                    } else if (format === E.GL_COMPRESSED_RGBA_S3TC_DXT5_EXT) {
                        const bit = texel * 3;
                        const bits = view.getUint16(at + 2 + (bit >> 3), true);
                        a = alpha[(bits >>> (bit & 7)) & 7];
                    }
                    out[dst + 3] = a;
                }
            }
        }
    }
    return out;
}
