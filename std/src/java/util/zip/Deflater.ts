import { requireNonNull } from '../../../jvm';

// java.util.zip.Deflater
// Writes valid DEFLATE (raw when nowrap, else zlib) using stored blocks only: no compression,
// but any inflater reads it back byte for byte. The level and strategy are accepted and ignored.
export class Deflater {
    static readonly DEFLATED = 8;
    static readonly NO_COMPRESSION = 0;
    static readonly BEST_SPEED = 1;
    static readonly BEST_COMPRESSION = 9;
    static readonly DEFAULT_COMPRESSION = -1;

    private readonly nowrap: boolean;
    private input: number[] = [];
    private output: Uint8Array | null = null;
    private outPos = 0;
    private finishing = false;
    private totalIn = 0;
    private totalOut = 0;

    // java.util.zip.Deflater.<init>(IZ)V
    constructor(_level: number = -1, nowrap: boolean = false) {
        this.nowrap = nowrap;
    }

    // java.util.zip.Deflater.setInput([BII)V
    setInput(b: Int8Array | null, off = 0, len?: number): void {
        const arr = requireNonNull(b);
        const count = (len ?? arr.length - off) | 0;
        for (let i = 0; i < count; i++) {
            this.input.push(arr[off + i] & 0xff);
        }
        this.totalIn += count;
    }

    // java.util.zip.Deflater.setLevel(I)V
    setLevel(_level: number): void {}

    // java.util.zip.Deflater.needsInput()Z
    needsInput(): boolean {
        return !this.finishing;
    }

    // java.util.zip.Deflater.finish()V
    finish(): void {
        this.finishing = true;
    }

    // java.util.zip.Deflater.finished()Z
    finished(): boolean {
        return this.output !== null && this.outPos >= this.output.length;
    }

    // java.util.zip.Deflater.deflate([BII)I
    deflate(b: Int8Array | null, off = 0, len?: number): number {
        const dst = requireNonNull(b);
        if (!this.finishing) {
            return 0;
        }
        if (this.output === null) {
            this.output = this.encode(this.input);
        }
        const count = Math.min((len ?? dst.length - off) | 0, this.output.length - this.outPos);
        for (let i = 0; i < count; i++) {
            dst[off + i] = (this.output[this.outPos + i] << 24) >> 24;
        }
        this.outPos += count;
        this.totalOut += count;
        return count;
    }

    private encode(data: number[]): Uint8Array {
        const out: number[] = [];
        if (!this.nowrap) {
            out.push(0x78, 0x01);
        }
        let pos = 0;
        do {
            const n = Math.min(0xffff, data.length - pos);
            const last = pos + n >= data.length ? 1 : 0;
            out.push(last, n & 0xff, n >>> 8, ~n & 0xff, (~n >>> 8) & 0xff);
            for (let i = 0; i < n; i++) {
                out.push(data[pos + i]);
            }
            pos += n;
        } while (pos < data.length);
        if (!this.nowrap) {
            let a = 1;
            let c = 0;
            for (const x of data) {
                a = (a + x) % 65521;
                c = (c + a) % 65521;
            }
            const adler = ((c << 16) | a) >>> 0;
            out.push(adler >>> 24, (adler >>> 16) & 0xff, (adler >>> 8) & 0xff, adler & 0xff);
        }
        return Uint8Array.from(out);
    }

    // java.util.zip.Deflater.getTotalIn()I
    getTotalIn(): number {
        return this.totalIn | 0;
    }

    // java.util.zip.Deflater.getTotalOut()I
    getTotalOut(): number {
        return this.totalOut | 0;
    }

    // java.util.zip.Deflater.reset()V
    reset(): void {
        this.input = [];
        this.output = null;
        this.outPos = 0;
        this.finishing = false;
        this.totalIn = 0;
        this.totalOut = 0;
    }

    // java.util.zip.Deflater.end()V
    end(): void {
        this.reset();
    }
}
