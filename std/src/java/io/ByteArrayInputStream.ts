import { InputStream } from './InputStream';

// java.io.ByteArrayInputStream
export class ByteArrayInputStream extends InputStream {
    // java.io.ByteArrayInputStream.buf:[B
    private readonly buf: Int8Array;
    // java.io.ByteArrayInputStream.pos:I
    private pos: number;
    // java.io.ByteArrayInputStream.count:I
    private readonly count: number;

    // java.io.ByteArrayInputStream.<init>([B)V
    // java.io.ByteArrayInputStream.<init>([BII)V
    constructor(data: Int8Array | null, offset = 0, length?: number) {
        super();
        if (data === null) throw new TypeError('NullPointerException');
        this.buf = data;
        this.pos = Math.max(0, offset | 0);
        this.count =
            length === undefined
                ? data.length
                : Math.min(data.length, (this.pos + Math.max(0, length | 0)) | 0);
    }

    /** Returns a zero-copy unsigned view of the remaining bytes and advances position to EOF. */
    readAllRemainingSync(): Uint8Array {
        const len = Math.max(0, this.count - this.pos);
        const view = new Uint8Array(this.buf.buffer, this.buf.byteOffset + this.pos, len);
        this.pos = this.count;
        return view;
    }

    // java.io.ByteArrayInputStream.read()I
    override read(): Promise<number>;
    // java.io.ByteArrayInputStream.read([BII)I
    override read(b: Int8Array | null, off: number, len: number): Promise<number>;
    // Implements the java.io.ByteArrayInputStream.read overloads above.
    override async read(b?: Int8Array | null, off = 0, len = 0): Promise<number> {
        if (b === undefined) {
            if (this.pos >= this.count) return -1;
            return this.buf[this.pos++] & 0xff;
        }
        if (b === null) throw new TypeError('NullPointerException');
        if (len <= 0) return 0;
        if (this.pos >= this.count) return -1;
        const avail = this.count - this.pos;
        const count = Math.min(len | 0, avail);
        for (let i = 0; i < count; i++) {
            b[(off | 0) + i] = this.buf[this.pos++];
        }
        return count;
    }

    // java.io.ByteArrayInputStream.available()I
    override available(): number {
        return Math.max(0, this.count - this.pos);
    }
}
