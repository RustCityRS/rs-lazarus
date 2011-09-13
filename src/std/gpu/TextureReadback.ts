// Copied by rs-lazarus from its std/src/gpu/TextureReadback.ts into the RuneScape 2 (rev 664)
// client (built 2011-09-13), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GLX as E } from './GlEnums';
import { bytesPerTexel, isFloatFormat, type LevelImage } from './TextureObject';

// OpenGL 2.1 §6.1.4 and table 6.1. Texture queries expand luminance into red alone.
const channels = new Map<number, readonly number[]>([
    [E.GL_RED, [0]], [E.GL_GREEN, [1]], [E.GL_BLUE, [2]], [E.GL_ALPHA, [3]],
    [E.GL_LUMINANCE, [0]], [E.GL_LUMINANCE_ALPHA, [0, 3]],
    [E.GL_RGB, [0, 1, 2]], [E.GL_BGR, [2, 1, 0]], [E.GL_RGBA, [0, 1, 2, 3]], [E.GL_BGRA, [2, 1, 0, 3]],
]);

// OpenGL 2.1 tables 3.8 and 3.11, bit widths in format order prior to REV.
const packedTypes = new Map<number, readonly [number, readonly number[], boolean]>([
    [0x8032, [1, [3, 3, 2], false]], [0x8362, [1, [3, 3, 2], true]],
    [0x8363, [2, [5, 6, 5], false]], [0x8364, [2, [5, 6, 5], true]],
    [0x8033, [2, [4, 4, 4, 4], false]], [0x8365, [2, [4, 4, 4, 4], true]],
    [0x8034, [2, [5, 5, 5, 1], false]], [0x8366, [2, [5, 5, 5, 1], true]],
    [0x8035, [4, [8, 8, 8, 8], false]], [0x8367, [4, [8, 8, 8, 8], true]],
    [0x8036, [4, [10, 10, 10, 2], false]], [0x8368, [4, [10, 10, 10, 2], true]],
]);

// OpenGL 2.1 glGetTexImage, including PACK_ALIGNMENT, row/image strides, skips and byte order.
export function packTextureImage(img: Omit<LevelImage, 'data'>, data: Uint8Array, format: number, type: number,
    pack: ReadonlyMap<number, number>, output: Uint8Array, is3D: boolean): number {
    const order = channels.get(format);
    if (!order) return E.GL_INVALID_ENUM;
    const packed = packedTypes.get(type);
    if (packed && (order.length !== packed[1].length || (order.length === 3 && format !== E.GL_RGB))) return E.GL_INVALID_OPERATION;
    const size = packed?.[0] ?? (type === E.GL_BYTE || type === E.GL_UNSIGNED_BYTE ? 1 :
        type === E.GL_SHORT || type === E.GL_UNSIGNED_SHORT || type === E.GL_HALF_FLOAT ? 2 :
        type === E.GL_FLOAT || type === E.GL_INT || type === E.GL_UNSIGNED_INT ? 4 : 0);
    if (!size) return E.GL_INVALID_ENUM;
    const pixel = packed ? size : size * order.length;
    const align = pack.get(E.GL_PACK_ALIGNMENT) ?? 4;
    const stride = Math.ceil(((pack.get(E.GL_PACK_ROW_LENGTH) || img.width) * pixel) / align) * align;
    const slice = stride * ((is3D && pack.get(E.GL_PACK_IMAGE_HEIGHT)) || img.height);
    const start = (pack.get(E.GL_PACK_SKIP_PIXELS) ?? 0) * pixel + (pack.get(E.GL_PACK_SKIP_ROWS) ?? 0) * stride +
        (is3D ? pack.get(E.GL_PACK_SKIP_IMAGES) ?? 0 : 0) * slice;
    if (!img.width || !img.height || !img.depth) return E.GL_NO_ERROR;
    if (start + (img.depth - 1) * slice + (img.height - 1) * stride + img.width * pixel > output.length) return E.GL_INVALID_OPERATION;
    const view = new DataView(output.buffer, output.byteOffset, output.byteLength);
    const little = !pack.get(E.GL_PACK_SWAP_BYTES);
    const hdr = isFloatFormat(img.internalFormat);
    const floats = hdr ? new DataView(data.buffer, data.byteOffset, data.byteLength) : null;
    const rgba = new Float64Array(4), srcBytes = bytesPerTexel(img.base, img.internalFormat);
    for (let z = 0, src = 0; z < img.depth; z++) {
        for (let y = 0; y < img.height; y++) {
            let dst = start + z * slice + y * stride;
            for (let x = 0; x < img.width; x++, src += srcBytes, dst += pixel) {
                if (floats) {
                    for (let c = 0; c < 4; c++) rgba[c] = img.internalFormat === E.GL_RGBA32F_ARB
                        ? floats.getFloat32(src + 4 * c, true) : floats.getFloat16(src + 2 * c, true);
                } else {
                    const rgb = img.base === E.GL_RGB || img.base === E.GL_RGBA;
                    rgba[0] = img.base === E.GL_ALPHA ? 0 : data[src] / 255;
                    rgba[1] = rgb ? data[src + 1] / 255 : 0;
                    rgba[2] = rgb ? data[src + 2] / 255 : 0;
                    rgba[3] = img.base === E.GL_RGBA ? data[src + 3] / 255 : img.base === E.GL_ALPHA ? data[src] / 255 :
                        img.base === E.GL_LUMINANCE_ALPHA ? data[src + 1] / 255 : 1;
                }
                let word = 0, shift = packed?.[2] ? 0 : size * 8;
                for (let c = 0; c < order.length; c++) {
                    const v = rgba[order[c]], at = dst + size * c;
                    if (packed) {
                        const bits = packed[1][c];
                        if (!packed[2]) shift -= bits;
                        word |= Math.round(Math.min(1, Math.max(0, v)) * (2 ** bits - 1)) << shift;
                        if (packed[2]) shift += bits;
                    } else if (type === E.GL_HALF_FLOAT) {
                        view.setFloat16(at, v, little);
                    } else if (type === E.GL_FLOAT) {
                        view.setFloat32(at, v, little);
                    } else {
                        const signed = type === E.GL_BYTE || type === E.GL_SHORT || type === E.GL_INT;
                        const value = Math.round(Math.min(1, Math.max(signed ? -1 : 0, v)) * (2 ** (size * 8 - Number(signed)) - 1));
                        if (size === 1) view.setUint8(at, value);
                        else if (size === 2) view.setUint16(at, value, little);
                        else view.setUint32(at, value, little);
                    }
                }
                if (packed) {
                    if (size === 1) view.setUint8(dst, word);
                    else if (size === 2) view.setUint16(dst, word, little);
                    else view.setUint32(dst, word, little);
                }
            }
        }
    }
    return E.GL_NO_ERROR;
}
