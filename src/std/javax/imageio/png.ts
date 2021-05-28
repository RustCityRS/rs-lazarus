// Copied by rs-lazarus from its std/src/javax/imageio/png.ts into the Old School RuneScape (rev
// 197) client (built 2021-05-28), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { IOException } from '../../java/io/IOException';
import { Inflater } from '../../java/util/zip/Inflater';

// PNG stores color samples independently of alpha. ImageIO callers can read those samples
// even when alpha is zero. Drawing through a browser canvas would premultiply them first.
// https://www.w3.org/TR/png-3/#6AlphaRepresentation
const SIGNATURE = [137, 80, 78, 71, 13, 10, 26, 10];
const CHANNELS = [1, 0, 3, 1, 2, 0, 4];
const SINGLE_PASS = [[0, 0, 1, 1]];
const ADAM7 = [[0, 0, 8, 8], [4, 0, 8, 8], [0, 4, 4, 8], [2, 0, 4, 4], [0, 2, 2, 4], [1, 0, 2, 2], [0, 1, 1, 2]];

/** PNG section 9.4, the Paeth predictor for one byte of a scanline. */
function paeth(left: number, above: number, corner: number): number {
    const p = left + above - corner;
    const a = Math.abs(p - left), b = Math.abs(p - above), c = Math.abs(p - corner);
    if (a <= b && a <= c) return left;
    return b <= c ? above : corner;
}

/** PNG sections 8 and 9. Each Adam7 pass starts with an empty previous scanline. */
function unfilter(row: Uint8Array, previous: Uint8Array | undefined, stride: number, filter: number): void {
    if (filter === 0) return;
    if (filter > 4) throw new IOException('Invalid PNG scanline filter');
    for (let i = 0; i < row.length; i++) {
        const left = i >= stride ? row[i - stride] : 0;
        const above = previous?.[i] ?? 0;
        if (filter === 1) row[i] += left;
        else if (filter === 2) row[i] += above;
        else if (filter === 3) row[i] += (left + above) >>> 1;
        else row[i] += paeth(left, above, i >= stride ? previous?.[i - stride] ?? 0 : 0);
    }
}

/** PNG sections 7.2 and 11.2.3. Sub-byte samples are packed most significant bit first. */
function sample(row: Uint8Array, at: number, depth: number): number {
    if (depth === 8) return row[at];
    if (depth === 16) return (row[at * 2] << 8) | row[at * 2 + 1];
    const bit = at * depth;
    return (row[bit >>> 3] >>> (8 - depth - (bit & 7))) & ((1 << depth) - 1);
}

/** javax.imageio.ImageIO.read, PNG scanlines expanded to straight ARGB for BufferedImage and Raster. */
export function readPng(bytes: Uint8Array): { width: number; height: number; pixels: Int32Array } | null {
    if (!SIGNATURE.every((value, i) => bytes[i] === value)) return null;
    const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    if (bytes.length < 33 || data.getUint32(8) !== 13 || data.getUint32(12) !== 0x49484452) throw new IOException('Invalid PNG header');
    const width = data.getUint32(16), height = data.getUint32(20);
    const depth = bytes[24], type = bytes[25], channels = CHANNELS[type];
    if (!width || !height || !channels || ![1, 2, 4, 8, 16].includes(depth) || (depth < 8 && type !== 0 && type !== 3) ||
        (depth === 16 && type === 3) || bytes[26] !== 0 || bytes[27] !== 0 || bytes[28] > 1) throw new IOException('Invalid PNG image format');
    const passes = bytes[28] === 0 ? SINGLE_PASS : ADAM7;
    const parts: Uint8Array[] = [];
    let palette: Uint8Array | undefined, alpha: Uint8Array | undefined;
    for (let at = 33; at + 12 <= bytes.length;) {
        const length = data.getUint32(at), tag = data.getUint32(at + 4);
        const start = at + 8;
        at += length + 12;
        if (at > bytes.length) throw new IOException('Truncated PNG chunk');
        if (tag === 0x49454e44) break; // IEND
        if (tag === 0x49444154) parts.push(bytes.subarray(start, start + length)); // IDAT
        else if (tag === 0x504c5445) palette = bytes.subarray(start, start + length); // PLTE
        else if (tag === 0x74524e53) alpha = bytes.subarray(start, start + length); // tRNS
    }
    const paletteWords = new Int32Array((palette?.length ?? 0) / 3);
    for (let i = 0; i < paletteWords.length; i++) {
        paletteWords[i] = ((alpha?.[i] ?? 255) << 24) | (palette![3 * i] << 16) | (palette![3 * i + 1] << 8) | palette![3 * i + 2];
    }
    const key = alpha && type !== 3 ? new DataView(alpha.buffer, alpha.byteOffset, alpha.byteLength) : undefined;
    const transparent = key && key.byteLength === (type === 0 ? 2 : 6);
    const keyR = transparent ? key.getUint16(0) : -1;
    const keyG = transparent && type === 2 ? key.getUint16(2) : -1;
    const keyB = transparent && type === 2 ? key.getUint16(4) : -1;
    const compressed = new Int8Array(parts.reduce((size, part) => size + part.length, 0));
    let inputOffset = 0;
    for (const part of parts) {
        compressed.set(part, inputOffset);
        inputOffset += part.length;
    }
    let scanlineBytes = 0;
    for (const [x, y, dx, dy] of passes) {
        if (x >= width || y >= height) continue;
        const rowBytes = Math.ceil(Math.ceil((width - x) / dx) * channels * depth / 8);
        scanlineBytes += (rowBytes + 1) * Math.ceil((height - y) / dy);
    }
    const destination = new Int8Array(scanlineBytes + 1);
    const inflater = new Inflater();
    inflater.setInput(compressed);
    if (inflater.inflate(destination) !== scanlineBytes) throw new IOException('Invalid PNG scanline length');
    const inflated = new Uint8Array(destination.buffer, 0, scanlineBytes);
    const stride = Math.ceil(channels * depth / 8), max = (1 << depth) - 1;
    const pixels = new Int32Array(width * height);
    let pos = 0;
    for (const [x0, y0, dx, dy] of passes) {
        if (x0 >= width || y0 >= height) continue;
        const rowBytes = Math.ceil(Math.ceil((width - x0) / dx) * channels * depth / 8);
        let previous: Uint8Array | undefined;
        for (let y = y0; y < height; y += dy) {
            const filter = inflated[pos++];
            if (pos + rowBytes > inflated.length) throw new IOException('Truncated PNG scanline');
            const row = inflated.subarray(pos, pos + rowBytes);
            pos += rowBytes;
            unfilter(row, previous, stride, filter);
            previous = row;
            for (let x = x0, at = 0; x < width; x += dx, at += channels) {
                const r = sample(row, at, depth);
                if (type === 3) {
                    if (r >= paletteWords.length) throw new IOException('Invalid PNG palette index');
                    pixels[y * width + x] = paletteWords[r];
                    continue;
                }
                const gray = type === 0 || type === 4;
                const g = gray ? r : sample(row, at + 1, depth);
                const b = gray ? r : sample(row, at + 2, depth);
                let a = max;
                if (type === 4 || type === 6) a = sample(row, at + channels - 1, depth);
                else if (r === keyR && (gray || (g === keyG && b === keyB))) a = 0;
                pixels[y * width + x] = depth === 8 ? (a << 24) | (r << 16) | (g << 8) | b :
                    (Math.round(a * 255 / max) << 24) | (Math.round(r * 255 / max) << 16) | (Math.round(g * 255 / max) << 8) | Math.round(b * 255 / max);
            }
        }
    }
    if (pos !== inflated.length) throw new IOException('Unexpected PNG scanline data');
    return { width, height, pixels };
}
