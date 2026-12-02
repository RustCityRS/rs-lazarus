// Baseline JPEG decoder for the images browsers get wrong: four components and no Adobe marker.
//
// Jagex stores images with transparency (647's loading screens) as JPEGs whose four components are
// YCbCr plus alpha. Java's AWT decoder reads them that way; a browser assumes CMYK and paints them
// teal and pink. Everything else stays with the browser's decoder (see Toolkit.createImage).

export interface DecodedJpeg {
    readonly width: number;
    readonly height: number;
    /** RGBA bytes, row by row. */
    readonly rgba: Uint8ClampedArray<ArrayBuffer>;
}

const ZIGZAG = new Int32Array([
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61,
    54, 47, 55, 62, 63,
]);

/** True for a JPEG with four components and no Adobe APP14 marker (Jagex's YCbCr + alpha). */
export function isYccaJpeg(data: Uint8Array): boolean {
    if (data.length < 4 || data[0] !== 0xff || data[1] !== 0xd8) return false;
    let adobe = false;
    let i = 2;
    while (i + 4 <= data.length) {
        if (data[i] !== 0xff) return false;
        const marker = data[i + 1];
        if (marker === 0xd8 || (marker >= 0xd0 && marker <= 0xd7) || marker === 0x01 || marker === 0xff) {
            i += marker === 0xff ? 1 : 2;
            continue;
        }
        const len = (data[i + 2] << 8) | data[i + 3];
        if (marker === 0xee) adobe = true;
        if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) {
            return !adobe && data[i + 9] === 4;
        }
        if (marker === 0xda) return false;
        i += 2 + len;
    }
    return false;
}

interface Huffman {
    readonly maxcode: Int32Array; // per length 1..16, the largest code (or -1)
    readonly valptr: Int32Array;
    readonly mincode: Int32Array;
    readonly values: Uint8Array;
}

function buildHuffman(counts: Uint8Array, values: Uint8Array): Huffman {
    const maxcode = new Int32Array(18).fill(-1);
    const valptr = new Int32Array(17);
    const mincode = new Int32Array(17);
    let code = 0;
    let k = 0;
    for (let len = 1; len <= 16; len++) {
        const n = counts[len - 1];
        valptr[len] = k;
        mincode[len] = code;
        if (n > 0) {
            code += n;
            k += n;
            maxcode[len] = code - 1;
        }
        code <<= 1;
    }
    maxcode[17] = 0x7fffffff;
    return { maxcode, valptr, mincode, values };
}

interface Component {
    readonly id: number;
    readonly h: number;
    readonly v: number;
    readonly tq: number;
    blocksPerLine: number;
    blocksPerColumn: number;
    pixels: Uint8Array; // blocksPerLine*8 x blocksPerColumn*8
    pred: number;
    dc: Huffman | null;
    ac: Huffman | null;
}

class BitReader {
    private bits = 0;
    private count = 0;
    constructor(
        private readonly data: Uint8Array,
        public pos: number,
    ) {}

    bit(): number {
        if (this.count === 0) {
            if (this.pos >= this.data.length) return 0;
            let byte = this.data[this.pos++];
            if (byte === 0xff) {
                const next = this.data[this.pos];
                if (next === 0x00) this.pos++;
                else if (next >= 0xd0 && next <= 0xd7) byte = 0; // marker ahead: feed zeros
                else byte = 0;
            }
            this.bits = byte;
            this.count = 8;
        }
        this.count--;
        return (this.bits >> this.count) & 1;
    }

    receive(n: number): number {
        let v = 0;
        for (let i = 0; i < n; i++) v = (v << 1) | this.bit();
        return v;
    }

    /** Skips to just after the next RSTn marker. */
    restart(): void {
        this.count = 0;
        while (this.pos + 1 < this.data.length) {
            if (this.data[this.pos] === 0xff && this.data[this.pos + 1] >= 0xd0 && this.data[this.pos + 1] <= 0xd7) {
                this.pos += 2;
                return;
            }
            this.pos++;
        }
    }
}

function decodeHuffman(r: BitReader, t: Huffman): number {
    let code = r.bit();
    let len = 1;
    while (len <= 16 && code > t.maxcode[len]) {
        code = (code << 1) | r.bit();
        len++;
    }
    if (len > 16) return 0;
    return t.values[t.valptr[len] + code - t.mincode[len]];
}

function extend(v: number, n: number): number {
    return n === 0 ? 0 : v < 1 << (n - 1) ? v - (1 << n) + 1 : v;
}

const COS = (() => {
    const c = new Float64Array(64);
    for (let x = 0; x < 8; x++) {
        for (let u = 0; u < 8; u++) {
            c[x * 8 + u] = (u === 0 ? Math.SQRT1_2 : 1) * Math.cos(((2 * x + 1) * u * Math.PI) / 16);
        }
    }
    return c;
})();

/** Inverse DCT of one dequantized 8x8 block (natural order) into 0..255 samples. */
function idct(coef: Float64Array, out: Uint8Array, outOffset: number, stride: number, tmp: Float64Array): void {
    for (let y = 0; y < 8; y++) {
        for (let x = 0; x < 8; x++) {
            let s = 0;
            for (let u = 0; u < 8; u++) s += COS[x * 8 + u] * coef[y * 8 + u];
            tmp[y * 8 + x] = s / 2;
        }
    }
    for (let x = 0; x < 8; x++) {
        for (let y = 0; y < 8; y++) {
            let s = 0;
            for (let v = 0; v < 8; v++) s += COS[y * 8 + v] * tmp[v * 8 + x];
            const value = Math.round(s / 2 + 128);
            out[outOffset + y * stride + x] = value < 0 ? 0 : value > 255 ? 255 : value;
        }
    }
}

/** Decodes a baseline four-component JPEG as YCbCr + alpha; null for anything it does not handle. */
export function decodeYccaJpeg(data: Uint8Array): DecodedJpeg | null {
    const quant: (Int32Array | null)[] = [null, null, null, null];
    const dcTables: (Huffman | null)[] = [null, null, null, null];
    const acTables: (Huffman | null)[] = [null, null, null, null];
    let components: Component[] = [];
    let width = 0;
    let height = 0;
    let hmax = 1;
    let vmax = 1;
    let restartInterval = 0;
    let mcusX = 0;
    let mcusY = 0;
    let decodedAny = false;

    let i = 2;
    while (i + 4 <= data.length) {
        if (data[i] !== 0xff) {
            i++;
            continue;
        }
        const marker = data[i + 1];
        if (marker === 0xd9) break;
        if (marker === 0xd8 || (marker >= 0xd0 && marker <= 0xd7) || marker === 0xff) {
            i += marker === 0xff ? 1 : 2;
            continue;
        }
        const len = (data[i + 2] << 8) | data[i + 3];
        const seg = i + 4;
        const end = i + 2 + len;
        switch (marker) {
            case 0xdb: {
                let p = seg;
                while (p < end) {
                    const pq = data[p] >> 4;
                    const tq = data[p] & 15;
                    p++;
                    const table = new Int32Array(64);
                    for (let k = 0; k < 64; k++) {
                        table[ZIGZAG[k]] = pq === 0 ? data[p + k] : (data[p + 2 * k] << 8) | data[p + 2 * k + 1];
                    }
                    p += pq === 0 ? 64 : 128;
                    quant[tq] = table;
                }
                break;
            }
            case 0xc0:
            case 0xc1: {
                if (data[seg] !== 8) return null;
                height = (data[seg + 1] << 8) | data[seg + 2];
                width = (data[seg + 3] << 8) | data[seg + 4];
                const n = data[seg + 5];
                components = [];
                for (let k = 0; k < n; k++) {
                    const base = seg + 6 + 3 * k;
                    components.push({
                        id: data[base],
                        h: data[base + 1] >> 4,
                        v: data[base + 1] & 15,
                        tq: data[base + 2],
                        blocksPerLine: 0,
                        blocksPerColumn: 0,
                        pixels: new Uint8Array(0),
                        pred: 0,
                        dc: null,
                        ac: null,
                    });
                }
                hmax = Math.max(...components.map((c) => c.h));
                vmax = Math.max(...components.map((c) => c.v));
                mcusX = Math.ceil(width / (8 * hmax));
                mcusY = Math.ceil(height / (8 * vmax));
                for (const c of components) {
                    c.blocksPerLine = mcusX * c.h;
                    c.blocksPerColumn = mcusY * c.v;
                    c.pixels = new Uint8Array(c.blocksPerLine * 8 * c.blocksPerColumn * 8);
                }
                break;
            }
            case 0xc2:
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
                return null; // progressive, lossless or arithmetic: not needed here
            case 0xc4: {
                let p = seg;
                while (p < end) {
                    const tc = data[p] >> 4;
                    const th = data[p] & 15;
                    const counts = data.subarray(p + 1, p + 17);
                    const total = counts.reduce((a, b) => a + b, 0);
                    const values = data.slice(p + 17, p + 17 + total);
                    (tc === 0 ? dcTables : acTables)[th] = buildHuffman(counts, values);
                    p += 17 + total;
                }
                break;
            }
            case 0xdd:
                restartInterval = (data[seg] << 8) | data[seg + 1];
                break;
            case 0xda: {
                const n = data[seg];
                const scan: Component[] = [];
                for (let k = 0; k < n; k++) {
                    const id = data[seg + 1 + 2 * k];
                    const tables = data[seg + 2 + 2 * k];
                    const c = components.find((x) => x.id === id);
                    if (c === undefined) return null;
                    c.dc = dcTables[tables >> 4];
                    c.ac = acTables[tables & 15];
                    c.pred = 0;
                    scan.push(c);
                }
                const r = new BitReader(data, end);
                decodeScan(r, scan, quant, mcusX, mcusY, restartInterval);
                decodedAny = true;
                // Continue after the entropy-coded data at the next non-RST marker.
                let p = r.pos;
                while (p + 1 < data.length && !(data[p] === 0xff && data[p + 1] !== 0 && !(data[p + 1] >= 0xd0 && data[p + 1] <= 0xd7))) p++;
                i = p;
                continue;
            }
            default:
                break;
        }
        i = end;
    }

    if (!decodedAny || width === 0 || height === 0 || components.length !== 4) return null;
    const rgba = new Uint8ClampedArray(width * height * 4);
    const [cy, cb, cr, ca] = components;
    const sample = (c: Component, x: number, y: number): number => {
        const sx = Math.floor((x * c.h) / hmax);
        const sy = Math.floor((y * c.v) / vmax);
        return c.pixels[sy * c.blocksPerLine * 8 + sx];
    };
    let o = 0;
    for (let y = 0; y < height; y++) {
        for (let x = 0; x < width; x++) {
            const Y = sample(cy, x, y);
            const Cb = sample(cb, x, y) - 128;
            const Cr = sample(cr, x, y) - 128;
            rgba[o++] = Y + 1.402 * Cr;
            rgba[o++] = Y - 0.344136 * Cb - 0.714136 * Cr;
            rgba[o++] = Y + 1.772 * Cb;
            rgba[o++] = sample(ca, x, y);
        }
    }
    return { width, height, rgba };
}

function decodeScan(
    r: BitReader,
    scan: Component[],
    quant: (Int32Array | null)[],
    mcusX: number,
    mcusY: number,
    restartInterval: number,
): void {
    const coef = new Float64Array(64);
    const tmp = new Float64Array(64);
    const block = (c: Component, row: number, col: number): void => {
        coef.fill(0);
        const q = quant[c.tq];
        if (q === null || c.dc === null || c.ac === null) return;
        const t = decodeHuffman(r, c.dc);
        c.pred += extend(r.receive(t), t);
        coef[0] = c.pred * q[0];
        for (let k = 1; k < 64; ) {
            const rs = decodeHuffman(r, c.ac);
            const s = rs & 15;
            const run = rs >> 4;
            if (s === 0) {
                if (run !== 15) break;
                k += 16;
                continue;
            }
            k += run;
            if (k > 63) break;
            const z = ZIGZAG[k];
            coef[z] = extend(r.receive(s), s) * q[z];
            k++;
        }
        const stride = c.blocksPerLine * 8;
        idct(coef, c.pixels, row * 8 * stride + col * 8, stride, tmp);
    };

    if (scan.length === 1) {
        // Non-interleaved: the component's own block grid, cropped to the image.
        const c = scan[0];
        const cols = Math.ceil(Math.ceil((mcusX * 8 * c.h) / 1) / 8);
        const rows = Math.ceil(Math.ceil((mcusY * 8 * c.v) / 1) / 8);
        let n = 0;
        for (let row = 0; row < rows; row++) {
            for (let col = 0; col < cols; col++) {
                if (restartInterval > 0 && n > 0 && n % restartInterval === 0) {
                    r.restart();
                    c.pred = 0;
                }
                block(c, row, col);
                n++;
            }
        }
        return;
    }
    let n = 0;
    for (let my = 0; my < mcusY; my++) {
        for (let mx = 0; mx < mcusX; mx++) {
            if (restartInterval > 0 && n > 0 && n % restartInterval === 0) {
                r.restart();
                for (const c of scan) c.pred = 0;
            }
            for (const c of scan) {
                for (let v = 0; v < c.v; v++) {
                    for (let h = 0; h < c.h; h++) block(c, my * c.v + v, mx * c.h + h);
                }
            }
            n++;
        }
    }
}
