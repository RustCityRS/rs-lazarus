// Copied by rs-lazarus from its std/src/java/awt/jpeg.ts into the Old School RuneScape (rev 154)
// client (built 2017-08-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// JPEG decoder: ITU T.81 baseline, extended and progressive Huffman processes, 8-bit samples.
//
// Synchronous, unlike the browser's decoders: javax.imageio.ImageIO.read returns without waiting, so
// the decompiled callers stay synchronous (742 decodes textures and sprites inside its draw calls).
// The output follows IJG libjpeg 6b, which Java's JPEGImageReader and AWT decoder are built on: the
// integer inverse DCT (jidctint.c), fancy upsampling of 2h1v and 2h2v chroma (jdsample.c) and
// fixed-point YCbCr conversion (jdcolor.c).
//
// Jagex also stores YCbCr plus alpha in four-component JPEGs without an Adobe marker.
// Toolkit's AWT decoder reports those through MediaTracker as an unsupported color conversion.

export interface DecodedJpeg {
    readonly width: number;
    readonly height: number;
    /** 1 (grayscale), 3 (colour) or 4 (colour and alpha). */
    readonly components: number;
    /** RGBA bytes, row by row. */
    readonly rgba: Uint8ClampedArray<ArrayBuffer>;
}

/** Data this decoder cannot read: Java's JPEG reader reports it as an IIOException. */
export class JpegError extends Error {
}

const ZIGZAG = new Int32Array([
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61,
    54, 47, 55, 62, 63,
    // T.81 G.1.2.2: a corrupt run can pass coefficient 63. libjpeg's natural order sends it to 63.
    63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
]);

/** sun.awt.image.JPEGImageDecoder publishes the frame dimensions before its four-component RGB conversion fails. */
export function fourComponentJpegSize(data: Uint8Array): { width: number; height: number } | null {
    if (data[0] !== 0xff || data[1] !== 0xd8) return null;
    let i = 2;
    while (i + 4 <= data.length) {
        if (data[i] !== 0xff) return null;
        const marker = data[i + 1];
        if (marker === 0xd9 || marker === 0xda) return null;
        if (marker === 0xd8 || (marker >= 0xd0 && marker <= 0xd7) || marker === 0x01 || marker === 0xff) {
            i += marker === 0xff ? 1 : 2;
            continue;
        }
        const len = (data[i + 2] << 8) | data[i + 3];
        if (len < 2 || i + 2 + len > data.length) return null;
        if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) {
            if (len !== 20 || data[i + 9] !== 4) return null;
            return { width: (data[i + 7] << 8) | data[i + 8], height: (data[i + 5] << 8) | data[i + 6] };
        }
        i += 2 + len;
    }
    return null;
}

const LOOKAHEAD = 9;

interface Huffman {
    /** By the next LOOKAHEAD bits: (code length << 8) | value, or 0 for a longer code. */
    readonly lookup: Uint16Array;
    /** Per code length 1..16, the largest code of that length, or -1. */
    readonly maxcode: Int32Array;
    readonly valptr: Int32Array;
    readonly mincode: Int32Array;
    readonly values: Uint8Array;
}

// T.81 Annex C: canonical codes, lengths 1..16, assigned in order of length.
function buildHuffman(counts: Uint8Array, values: Uint8Array): Huffman {
    const maxcode = new Int32Array(18).fill(-1);
    const valptr = new Int32Array(17);
    const mincode = new Int32Array(17);
    const lookup = new Uint16Array(1 << LOOKAHEAD);
    let code = 0;
    let k = 0;
    for (let len = 1; len <= 16; len++) {
        const n = counts[len - 1];
        valptr[len] = k;
        mincode[len] = code;
        for (let i = 0; i < n; i++, code++, k++) {
            if (len <= LOOKAHEAD) {
                const shift = LOOKAHEAD - len;
                lookup.fill((len << 8) | values[k], code << shift, (code + 1) << shift);
            }
        }
        if (n > 0) maxcode[len] = code - 1;
        code <<= 1;
    }
    maxcode[17] = 0x7fffffff;
    return { lookup, maxcode, valptr, mincode, values };
}

/** The entropy-coded segment of one scan. A marker ends it; libjpeg then supplies zero bits. */
class BitReader {
    private buffer = 0;
    private bits = 0;
    private atMarker = false;

    // Creates the entropy bit reader for the JPEG fallback used by javax.imageio.ImageIO.
    constructor(
        private readonly data: Uint8Array,
        private pos: number,
    ) {
    }

    /** At least 25 bits buffered. 0xFF 0x00 is a stuffed 0xFF byte. */
    private fill(): void {
        const data = this.data;
        while (this.bits <= 24) {
            let byte = 0;
            if (!this.atMarker && this.pos < data.length) {
                byte = data[this.pos];
                if (byte === 0xff) {
                    if (data[this.pos + 1] === 0) {
                        this.pos += 2;
                    } else {
                        this.atMarker = true;
                        byte = 0;
                    }
                } else {
                    this.pos++;
                }
            }
            this.buffer = (this.buffer << 8) | byte;
            this.bits += 8;
        }
    }

    // Reads a JPEG entropy bit, accounting for byte stuffing.
    bit(): number {
        if (this.bits === 0) {
            this.fill();
        }
        return (this.buffer >>> --this.bits) & 1;
    }

    /** The next n bits (0..16) as an unsigned value. */
    receive(n: number): number {
        if (n === 0) {
            return 0;
        }
        if (this.bits < n) {
            this.fill();
        }
        this.bits -= n;
        return (this.buffer >>> this.bits) & ((1 << n) - 1);
    }

    /** T.81 F.2.2.1 EXTEND: n bits of a signed difference or coefficient. */
    receiveExtend(n: number): number {
        if (n === 0) {
            return 0;
        }
        if (n > 16) {
            throw new JpegError('Corrupt JPEG data: bad Huffman code');
        }
        const v = this.receive(n);
        return v < 1 << (n - 1) ? v - (1 << n) + 1 : v;
    }

    // Reads a Huffman code from the JPEG entropy stream.
    decode(table: Huffman): number {
        if (this.bits < 16) {
            this.fill();
        }
        const entry = table.lookup[(this.buffer >>> (this.bits - LOOKAHEAD)) & ((1 << LOOKAHEAD) - 1)];
        if (entry !== 0) {
            this.bits -= entry >> 8;
            return entry & 255;
        }
        for (let len = LOOKAHEAD + 1; len <= 16; len++) {
            const code = (this.buffer >>> (this.bits - len)) & ((1 << len) - 1);
            if (code <= table.maxcode[len]) {
                this.bits -= len;
                return table.values[table.valptr[len] + code - table.mincode[len]];
            }
        }
        // libjpeg warns about the corrupt code and continues with value 0.
        this.bits -= 16;
        return 0;
    }

    /** RSTn: the next interval starts byte-aligned after the marker. */
    restart(): void {
        this.buffer = this.bits = 0;
        this.atMarker = false;
        const data = this.data;
        for (let p = this.pos; p + 1 < data.length; p++) {
            if (data[p] !== 0xff) {
                continue;
            }
            const marker = data[p + 1];
            if (marker >= 0xd0 && marker <= 0xd7) {
                this.pos = p + 2;
                return;
            }
            if (marker !== 0 && marker !== 0xff) {
                // Another segment: the scan is truncated.
                this.pos = p;
                this.atMarker = true;
                return;
            }
        }
        this.pos = data.length;
    }

    /** The offset of the marker after this scan's data. */
    nextMarker(): number {
        const data = this.data;
        let p = this.pos;
        while (p + 1 < data.length) {
            const marker = data[p + 1];
            if (data[p] === 0xff && marker !== 0 && marker !== 0xff && !(marker >= 0xd0 && marker <= 0xd7)) {
                break;
            }
            p++;
        }
        return p;
    }
}

interface Component {
    readonly id: number;
    readonly h: number;
    readonly v: number;
    readonly tq: number;
    /** The quantization table in use at the component's first scan (libjpeg latches it there). */
    quant: Int32Array | null;
    /** Whole MCUs of blocks, as an interleaved scan covers them. */
    readonly blocksPerLine: number;
    readonly blocksPerColumn: number;
    /** 64 quantized coefficients per block, in natural order. */
    readonly coefs: Int32Array;
    pred: number;
    dc: Huffman | null;
    ac: Huffman | null;
}

interface Frame {
    readonly width: number;
    readonly height: number;
    readonly progressive: boolean;
    readonly hmax: number;
    readonly vmax: number;
    readonly mcusX: number;
    readonly mcusY: number;
    readonly components: Component[];
}

function readFrame(data: Uint8Array, seg: number, progressive: boolean): Frame {
    if (data[seg] !== 8) throw new JpegError('Unsupported JPEG data precision ' + data[seg]);
    const height = (data[seg + 1] << 8) | data[seg + 2];
    const width = (data[seg + 3] << 8) | data[seg + 4];
    const n = data[seg + 5];
    if (width === 0 || height === 0) throw new JpegError('Empty JPEG image (DNL not supported)');
    if (n !== 1 && n !== 3 && n !== 4) throw new JpegError('Unsupported JPEG component count ' + n);
    const sampling: { id: number; h: number; v: number; tq: number }[] = [];
    for (let k = 0; k < n; k++) {
        const base = seg + 6 + 3 * k;
        const h = data[base + 1] >> 4;
        const v = data[base + 1] & 15;
        if (h < 1 || h > 4 || v < 1 || v > 4) throw new JpegError('Bogus JPEG sampling factors');
        sampling.push({ id: data[base], h, v, tq: data[base + 2] & 3 });
    }
    const hmax = Math.max(...sampling.map((c) => c.h));
    const vmax = Math.max(...sampling.map((c) => c.v));
    const mcusX = Math.ceil(width / (8 * hmax));
    const mcusY = Math.ceil(height / (8 * vmax));
    const components = sampling.map((c): Component => {
        if (hmax % c.h !== 0 || vmax % c.v !== 0) throw new JpegError('Fractional JPEG sampling not implemented');
        const blocksPerLine = mcusX * c.h;
        const blocksPerColumn = mcusY * c.v;
        return {
            ...c,
            quant: null,
            blocksPerLine,
            blocksPerColumn,
            coefs: new Int32Array(blocksPerLine * blocksPerColumn * 64),
            pred: 0,
            dc: null,
            ac: null,
        };
    });
    return { width, height, progressive, hmax, vmax, mcusX, mcusY, components };
}

/** One scan's entropy-coded data into its components' coefficients (T.81 F.2 and G.2, libjpeg jdhuff.c and jdphuff.c). */
function decodeScan(r: BitReader, frame: Frame, scan: Component[], ss: number, se: number, ah: number, al: number, restartInterval: number): void {
    let eobrun = 0;
    const p1 = 1 << al;
    const m1 = -1 << al;

    const sequential = (c: Component, off: number): void => {
        const coefs = c.coefs;
        c.pred += r.receiveExtend(r.decode(c.dc!));
        coefs[off] = c.pred;
        for (let k = 1; k < 64; k++) {
            const rs = r.decode(c.ac!);
            const s = rs & 15;
            const run = rs >> 4;
            if (s === 0) {
                if (run !== 15) break;
                k += 15;
                continue;
            }
            k += run;
            coefs[off + ZIGZAG[k]] = r.receiveExtend(s);
        }
    };
    const dcFirst = (c: Component, off: number): void => {
        c.pred += r.receiveExtend(r.decode(c.dc!));
        c.coefs[off] = c.pred << al;
    };
    const dcRefine = (c: Component, off: number): void => {
        if (r.bit()) c.coefs[off] |= p1;
    };
    const acFirst = (c: Component, off: number): void => {
        if (eobrun > 0) {
            eobrun--;
            return;
        }
        const coefs = c.coefs;
        for (let k = ss; k <= se; k++) {
            const rs = r.decode(c.ac!);
            const s = rs & 15;
            const run = rs >> 4;
            if (s === 0) {
                if (run !== 15) {
                    eobrun = (1 << run) - 1 + r.receive(run);
                    break;
                }
                k += 15;
                continue;
            }
            k += run;
            coefs[off + ZIGZAG[k]] = r.receiveExtend(s) << al;
        }
    };
    // Correction bits for coefficients already nonzero, then the newly nonzero one, after `run` zero ones.
    const acRefine = (c: Component, off: number): void => {
        const coefs = c.coefs;
        let k = ss;
        if (eobrun === 0) {
            for (; k <= se; k++) {
                const rs = r.decode(c.ac!);
                let run = rs >> 4;
                let value = 0;
                if ((rs & 15) !== 0) {
                    value = r.bit() ? p1 : m1;
                } else if (run !== 15) {
                    eobrun = (1 << run) + r.receive(run);
                    break;
                }
                for (; k <= se; k++) {
                    const z = off + ZIGZAG[k];
                    const coef = coefs[z];
                    if (coef !== 0) {
                        if (r.bit() && (coef & p1) === 0) coefs[z] = coef >= 0 ? coef + p1 : coef + m1;
                    } else if (--run < 0) break;
                }
                if (value !== 0 && k <= se) coefs[off + ZIGZAG[k]] = value;
            }
        }
        if (eobrun > 0) {
            for (; k <= se; k++) {
                const z = off + ZIGZAG[k];
                const coef = coefs[z];
                if (coef !== 0 && r.bit() && (coef & p1) === 0) coefs[z] = coef >= 0 ? coef + p1 : coef + m1;
            }
            eobrun--;
        }
    };

    const block = !frame.progressive ? sequential : ss === 0 ? (ah === 0 ? dcFirst : dcRefine) : ah === 0 ? acFirst : acRefine;
    let mcu = 0;
    const nextMcu = (): void => {
        if (restartInterval > 0 && mcu > 0 && mcu % restartInterval === 0) {
            r.restart();
            eobrun = 0;
            for (const c of scan) c.pred = 0;
        }
        mcu++;
    };
    if (scan.length === 1) {
        // A non-interleaved scan covers only the component's own blocks (T.81 A.2.2).
        const c = scan[0];
        const cols = Math.ceil(Math.ceil((frame.width * c.h) / frame.hmax) / 8);
        const rows = Math.ceil(Math.ceil((frame.height * c.v) / frame.vmax) / 8);
        for (let row = 0; row < rows; row++) {
            for (let col = 0; col < cols; col++) {
                nextMcu();
                block(c, (row * c.blocksPerLine + col) * 64);
            }
        }
        return;
    }
    for (let my = 0; my < frame.mcusY; my++) {
        for (let mx = 0; mx < frame.mcusX; mx++) {
            nextMcu();
            for (const c of scan) {
                for (let v = 0; v < c.v; v++) {
                    const row = my * c.v + v;
                    for (let h = 0; h < c.h; h++) block(c, (row * c.blocksPerLine + mx * c.h + h) * 64);
                }
            }
        }
    }
}

// libjpeg jidctint.c (JDCT_ISLOW): the slow-but-accurate integer inverse DCT, CONST_BITS 13, PASS1_BITS 2.
const FIX_0_298631336 = 2446;
const FIX_0_390180644 = 3196;
const FIX_0_541196100 = 4433;
const FIX_0_765366865 = 6270;
const FIX_0_899976223 = 7373;
const FIX_1_175875602 = 9633;
const FIX_1_501321110 = 12299;
const FIX_1_847759065 = 15137;
const FIX_1_961570560 = 16069;
const FIX_2_053119869 = 16819;
const FIX_2_562915447 = 20995;
const FIX_3_072711026 = 25172;

/** One block's dequantized inverse DCT into 0..255 samples. `ws` holds 64 ints. */
function idctBlock(coefs: Int32Array, off: number, q: Int32Array, out: Uint8ClampedArray, outOff: number, stride: number, ws: Int32Array): void {
    // Pass 1: columns, scaled up by 2^PASS1_BITS.
    for (let col = 0; col < 8; col++) {
        const i = off + col;
        if ((coefs[i + 8] | coefs[i + 16] | coefs[i + 24] | coefs[i + 32] | coefs[i + 40] | coefs[i + 48] | coefs[i + 56]) === 0) {
            const dc = (coefs[i] * q[col]) << 2;
            for (let row = 0; row < 64; row += 8) ws[row + col] = dc;
            continue;
        }
        const d2 = coefs[i + 16] * q[col + 16];
        const d6 = coefs[i + 48] * q[col + 48];
        let z1 = (d2 + d6) * FIX_0_541196100;
        const e2 = z1 - d6 * FIX_1_847759065;
        const e3 = z1 + d2 * FIX_0_765366865;
        const d0 = coefs[i] * q[col];
        const d4 = coefs[i + 32] * q[col + 32];
        const e0 = (d0 + d4) * 8192;
        const e1 = (d0 - d4) * 8192;
        const t10 = e0 + e3;
        const t13 = e0 - e3;
        const t11 = e1 + e2;
        const t12 = e1 - e2;

        let o0 = coefs[i + 56] * q[col + 56];
        let o1 = coefs[i + 40] * q[col + 40];
        let o2 = coefs[i + 24] * q[col + 24];
        let o3 = coefs[i + 8] * q[col + 8];
        z1 = o0 + o3;
        let z2 = o1 + o2;
        let z3 = o0 + o2;
        let z4 = o1 + o3;
        const z5 = (z3 + z4) * FIX_1_175875602;
        o0 *= FIX_0_298631336;
        o1 *= FIX_2_053119869;
        o2 *= FIX_3_072711026;
        o3 *= FIX_1_501321110;
        z1 *= -FIX_0_899976223;
        z2 *= -FIX_2_562915447;
        z3 = z3 * -FIX_1_961570560 + z5;
        z4 = z4 * -FIX_0_390180644 + z5;
        o0 += z1 + z3;
        o1 += z2 + z4;
        o2 += z2 + z3;
        o3 += z1 + z4;

        ws[col] = (t10 + o3 + 1024) >> 11;
        ws[col + 56] = (t10 - o3 + 1024) >> 11;
        ws[col + 8] = (t11 + o2 + 1024) >> 11;
        ws[col + 48] = (t11 - o2 + 1024) >> 11;
        ws[col + 16] = (t12 + o1 + 1024) >> 11;
        ws[col + 40] = (t12 - o1 + 1024) >> 11;
        ws[col + 24] = (t13 + o0 + 1024) >> 11;
        ws[col + 32] = (t13 - o0 + 1024) >> 11;
    }
    // Pass 2: rows, descaled by 2^(CONST_BITS + PASS1_BITS + 3) and level-shifted to unsigned samples.
    for (let row = 0; row < 64; row += 8) {
        const o = outOff + (row >> 3) * stride;
        if ((ws[row + 1] | ws[row + 2] | ws[row + 3] | ws[row + 4] | ws[row + 5] | ws[row + 6] | ws[row + 7]) === 0) {
            out.fill(((ws[row] + 16) >> 5) + 128, o, o + 8);
            continue;
        }
        const d2 = ws[row + 2];
        const d6 = ws[row + 6];
        let z1 = (d2 + d6) * FIX_0_541196100;
        const e2 = z1 - d6 * FIX_1_847759065;
        const e3 = z1 + d2 * FIX_0_765366865;
        const e0 = (ws[row] + ws[row + 4]) * 8192;
        const e1 = (ws[row] - ws[row + 4]) * 8192;
        const t10 = e0 + e3;
        const t13 = e0 - e3;
        const t11 = e1 + e2;
        const t12 = e1 - e2;

        let o0 = ws[row + 7];
        let o1 = ws[row + 5];
        let o2 = ws[row + 3];
        let o3 = ws[row + 1];
        z1 = o0 + o3;
        let z2 = o1 + o2;
        let z3 = o0 + o2;
        let z4 = o1 + o3;
        const z5 = (z3 + z4) * FIX_1_175875602;
        o0 *= FIX_0_298631336;
        o1 *= FIX_2_053119869;
        o2 *= FIX_3_072711026;
        o3 *= FIX_1_501321110;
        z1 *= -FIX_0_899976223;
        z2 *= -FIX_2_562915447;
        z3 = z3 * -FIX_1_961570560 + z5;
        z4 = z4 * -FIX_0_390180644 + z5;
        o0 += z1 + z3;
        o1 += z2 + z4;
        o2 += z2 + z3;
        o3 += z1 + z4;

        out[o] = ((t10 + o3 + 131072) >> 18) + 128;
        out[o + 7] = ((t10 - o3 + 131072) >> 18) + 128;
        out[o + 1] = ((t11 + o2 + 131072) >> 18) + 128;
        out[o + 6] = ((t11 - o2 + 131072) >> 18) + 128;
        out[o + 2] = ((t12 + o1 + 131072) >> 18) + 128;
        out[o + 5] = ((t12 - o1 + 131072) >> 18) + 128;
        out[o + 3] = ((t13 + o0 + 131072) >> 18) + 128;
        out[o + 4] = ((t13 - o0 + 131072) >> 18) + 128;
    }
}

/** A component's samples at full image size (libjpeg jdsample.c with do_fancy_upsampling). */
function upsample(frame: Frame, c: Component): Uint8ClampedArray {
    const stride = c.blocksPerLine * 8;
    const plane = new Uint8ClampedArray(stride * c.blocksPerColumn * 8);
    const ws = new Int32Array(64);
    const q = c.quant ?? new Int32Array(64);
    for (let row = 0; row < c.blocksPerColumn; row++) {
        for (let col = 0; col < c.blocksPerLine; col++) {
            idctBlock(c.coefs, (row * c.blocksPerLine + col) * 64, q, plane, row * 8 * stride + col * 8, stride, ws);
        }
    }
    const { width, height } = frame;
    const fx = frame.hmax / c.h;
    const fy = frame.vmax / c.v;
    if (fx === 1 && fy === 1) {
        if (stride === width) return plane.subarray(0, width * height);
        const out = new Uint8ClampedArray(width * height);
        for (let y = 0; y < height; y++) out.set(plane.subarray(y * stride, y * stride + width), y * width);
        return out;
    }
    // The downsampled size: the samples the encoder took from the image, without block padding.
    const cw = Math.ceil((width * c.h) / frame.hmax);
    const ch = Math.ceil((height * c.v) / frame.vmax);
    const out = new Uint8ClampedArray(width * height);
    const row = new Uint8ClampedArray(2 * cw);
    if (fx === 2 && fy === 1 && cw > 2) {
        // h2v1_fancy_upsample: 3/4 of the nearer sample, 1/4 of the further one.
        for (let y = 0; y < height; y++) {
            const s = y * stride;
            let invalue = plane[s];
            row[0] = invalue;
            row[1] = (invalue * 3 + plane[s + 1] + 2) >> 2;
            for (let x = 1; x < cw - 1; x++) {
                invalue = plane[s + x] * 3;
                row[2 * x] = (invalue + plane[s + x - 1] + 1) >> 2;
                row[2 * x + 1] = (invalue + plane[s + x + 1] + 2) >> 2;
            }
            invalue = plane[s + cw - 1];
            row[2 * cw - 2] = (invalue * 3 + plane[s + cw - 2] + 1) >> 2;
            row[2 * cw - 1] = invalue;
            out.set(row.subarray(0, width), y * width);
        }
        return out;
    }
    if (fx === 2 && fy === 2 && cw > 2) {
        // h2v2_fancy_upsample: the same triangle filter vertically, with the first and last rows repeated as context.
        for (let y = 0; y < height; y++) {
            const near = y >> 1;
            const far = y & 1 ? Math.min(near + 1, ch - 1) : Math.max(near - 1, 0);
            const s0 = near * stride;
            const s1 = far * stride;
            let thiscolsum = plane[s0] * 3 + plane[s1];
            let nextcolsum = plane[s0 + 1] * 3 + plane[s1 + 1];
            row[0] = (thiscolsum * 4 + 8) >> 4;
            row[1] = (thiscolsum * 3 + nextcolsum + 7) >> 4;
            let lastcolsum = thiscolsum;
            thiscolsum = nextcolsum;
            for (let x = 1; x < cw - 1; x++) {
                nextcolsum = plane[s0 + x + 1] * 3 + plane[s1 + x + 1];
                row[2 * x] = (thiscolsum * 3 + lastcolsum + 8) >> 4;
                row[2 * x + 1] = (thiscolsum * 3 + nextcolsum + 7) >> 4;
                lastcolsum = thiscolsum;
                thiscolsum = nextcolsum;
            }
            row[2 * cw - 2] = (thiscolsum * 3 + lastcolsum + 8) >> 4;
            row[2 * cw - 1] = (thiscolsum * 4 + 7) >> 4;
            out.set(row.subarray(0, width), y * width);
        }
        return out;
    }
    // int_upsample: each sample repeated over its fx x fy pixels.
    for (let y = 0; y < height; y++) {
        const s = Math.floor(y / fy) * stride;
        for (let x = 0; x < width; x++) out[y * width + x] = plane[s + Math.floor(x / fx)];
    }
    return out;
}

// libjpeg jdcolor.c: YCbCr to RGB in 16-bit fixed point.
const CR_R = new Int32Array(256);
const CB_B = new Int32Array(256);
const CR_G = new Int32Array(256);
const CB_G = new Int32Array(256);
for (let i = 0; i < 256; i++) {
    const x = i - 128;
    CR_R[i] = (91881 * x + 32768) >> 16;
    CB_B[i] = (116130 * x + 32768) >> 16;
    CR_G[i] = -46802 * x;
    CB_G[i] = -22554 * x + 32768;
}

function readJfif(data: Uint8Array, seg: number, end: number): boolean {
    return end - seg >= 5 && data[seg] === 0x4a && data[seg + 1] === 0x46 && data[seg + 2] === 0x49 && data[seg + 3] === 0x46 && data[seg + 4] === 0;
}

/** The APP14 Adobe transform flag (0 none, 1 YCbCr, 2 YCCK), or -1 without the marker. */
function readAdobe(data: Uint8Array, seg: number, end: number): number {
    const tag = data[seg] === 0x41 && data[seg + 1] === 0x64 && data[seg + 2] === 0x6f && data[seg + 3] === 0x62 && data[seg + 4] === 0x65;
    return tag && end - seg >= 12 ? data[seg + 11] : -1;
}

/**
 * Decodes an 8-bit Huffman-coded JPEG (SOF0, SOF1 or SOF2) to RGBA. Three components are YCbCr unless an
 * Adobe marker or R, G, B component ids say RGB, as in libjpeg; four without an Adobe marker are YCbCr + alpha.
 * Throws JpegError for what Java's reader would also reject: other processes and precisions, CMYK and YCCK.
 */
export function decodeJpeg(data: Uint8Array): DecodedJpeg {
    if (data.length < 4 || data[0] !== 0xff || data[1] !== 0xd8) throw new JpegError('Not a JPEG file: starts with 0x' + (data[0] ?? 0).toString(16));
    const quant: (Int32Array | null)[] = [null, null, null, null];
    const dcTables: (Huffman | null)[] = [null, null, null, null];
    const acTables: (Huffman | null)[] = [null, null, null, null];
    let frame: Frame | null = null;
    let restartInterval = 0;
    let jfif = false;
    let adobe = -1;
    let scans = 0;

    let i = 2;
    while (i + 1 < data.length) {
        if (data[i] !== 0xff) {
            i++;
            continue;
        }
        const marker = data[i + 1];
        if (marker === 0xff) {
            i++;
            continue;
        }
        if (marker === 0xd9) break;
        if (marker === 0xd8 || marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) {
            i += 2;
            continue;
        }
        if (i + 4 > data.length) break;
        const seg = i + 4;
        const end = i + 2 + ((data[i + 2] << 8) | data[i + 3]);
        if (end > data.length) break;
        switch (marker) {
            case 0xdb:
                for (let p = seg; p < end; ) {
                    const pq = data[p] >> 4;
                    const tq = data[p] & 3;
                    p++;
                    const table = new Int32Array(64);
                    for (let k = 0; k < 64; k++) {
                        table[ZIGZAG[k]] = pq === 0 ? data[p + k] : (data[p + 2 * k] << 8) | data[p + 2 * k + 1];
                    }
                    p += pq === 0 ? 64 : 128;
                    quant[tq] = table;
                }
                break;
            case 0xc4:
                for (let p = seg; p < end; ) {
                    const tc = data[p] >> 4;
                    const th = data[p] & 3;
                    const counts = data.subarray(p + 1, p + 17);
                    let total = 0;
                    for (let k = 0; k < 16; k++) total += counts[k];
                    (tc === 0 ? dcTables : acTables)[th] = buildHuffman(counts, data.slice(p + 17, p + 17 + total));
                    p += 17 + total;
                }
                break;
            case 0xdd:
                restartInterval = (data[seg] << 8) | data[seg + 1];
                break;
            case 0xe0:
                jfif ||= readJfif(data, seg, end);
                break;
            case 0xee:
                if (adobe < 0) adobe = readAdobe(data, seg, end);
                break;
            case 0xc0:
            case 0xc1:
            case 0xc2:
                if (frame !== null) throw new JpegError('Invalid JPEG file structure: two SOF markers');
                frame = readFrame(data, seg, marker === 0xc2);
                break;
            case 0xc3:
            case 0xc5:
            case 0xc6:
            case 0xc7:
            case 0xc9:
            case 0xca:
            case 0xcb:
            case 0xcd:
            case 0xce:
            case 0xcf:
                throw new JpegError('Unsupported JPEG process: SOF type 0x' + marker.toString(16));
            case 0xda: {
                if (frame === null) throw new JpegError('Invalid JPEG file structure: SOS before SOF');
                const n = data[seg];
                const scan: Component[] = [];
                for (let k = 0; k < n; k++) {
                    const c = frame.components.find((x) => x.id === data[seg + 1 + 2 * k]);
                    if (c === undefined) throw new JpegError('Invalid component ID in SOS');
                    const tables = data[seg + 2 + 2 * k];
                    c.dc = dcTables[(tables >> 4) & 3];
                    c.ac = acTables[tables & 3];
                    c.pred = 0;
                    c.quant ??= quant[c.tq];
                    if (c.quant === null) throw new JpegError('Quantization table 0x' + c.tq.toString(16) + ' was not defined');
                    scan.push(c);
                }
                const p = seg + 1 + 2 * n;
                const ss = frame.progressive ? data[p] : 0;
                const se = frame.progressive ? data[p + 1] : 63;
                const ah = frame.progressive ? data[p + 2] >> 4 : 0;
                const al = frame.progressive ? data[p + 2] & 15 : 0;
                if (ss > se || se > 63 || (ss === 0 && se !== 0 && frame.progressive) || (ss !== 0 && n !== 1)) {
                    throw new JpegError('Invalid progressive parameters Ss=' + ss + ' Se=' + se);
                }
                for (const c of scan) {
                    if (((ss === 0 && ah === 0) && c.dc === null) || (se !== 0 && c.ac === null)) throw new JpegError('Huffman table was not defined');
                }
                const r = new BitReader(data, end);
                decodeScan(r, frame, scan, ss, se, ah, al, restartInterval);
                scans++;
                i = r.nextMarker();
                continue;
            }
            default:
                break;
        }
        i = end;
    }
    if (frame === null || scans === 0) throw new JpegError('JPEG datastream contains no image');

    const { width, height, components } = frame;
    const planes = components.map((c) => upsample(frame, c));
    const rgba = new Uint8ClampedArray(width * height * 4);
    const pixels = width * height;
    if (components.length === 1) {
        const [y] = planes;
        for (let p = 0, o = 0; p < pixels; p++, o += 4) {
            rgba[o] = rgba[o + 1] = rgba[o + 2] = y[p];
            rgba[o + 3] = 255;
        }
    } else {
        if (components.length === 4 && adobe >= 0) throw new JpegError('Unsupported Image Type'); // CMYK and YCCK
        const ids = components.map((c) => c.id).join();
        const rgb = components.length === 3 && !jfif && (adobe === 0 || (adobe < 0 && ids === '82,71,66'));
        const [p0, p1, p2] = planes;
        if (rgb) {
            for (let p = 0, o = 0; p < pixels; p++, o += 4) {
                rgba[o] = p0[p];
                rgba[o + 1] = p1[p];
                rgba[o + 2] = p2[p];
                rgba[o + 3] = 255;
            }
        } else {
            for (let p = 0, o = 0; p < pixels; p++, o += 4) {
                const y = p0[p];
                const cb = p1[p];
                const cr = p2[p];
                rgba[o] = y + CR_R[cr];
                rgba[o + 1] = y + ((CB_G[cb] + CR_G[cr]) >> 16);
                rgba[o + 2] = y + CB_B[cb];
                rgba[o + 3] = 255;
            }
            if (components.length === 4) {
                const alpha = planes[3];
                for (let p = 0, o = 3; p < pixels; p++, o += 4) rgba[o] = alpha[p];
            }
        }
    }
    return { width, height, components: components.length, rgba };
}
