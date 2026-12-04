import { InputStream } from './InputStream';

// java.io.FilterInputStream
export class FilterInputStream extends InputStream {
    // java.io.FilterInputStream.in:Ljava/io/InputStream;
    protected input: InputStream | null;

    // java.io.FilterInputStream.<init>(Ljava/io/InputStream;)V
    constructor(input: InputStream | null) {
        super();
        this.input = input;
    }

    /** The wrapped stream, for synchronous readers that need to reach the in-memory source. */
    $inner(): InputStream | null {
        return this.input;
    }

    // java.io.FilterInputStream.read()I
    override read(): Promise<number>;
    // java.io.FilterInputStream.read([BII)I
    override read(b: Int8Array | null, off: number, len: number): Promise<number>;
    // Implements the java.io.FilterInputStream.read overloads above.
    override async read(b?: Int8Array | null, off = 0, len = 0): Promise<number> {
        if (this.input === null) return -1;
        if (b === undefined) return await this.input.read();
        return await this.input.read(b, off ?? 0, len ?? (b ? b.length : 0));
    }

    // java.io.FilterInputStream.available()I
    override available(): number {
        return this.input?.available() ?? 0;
    }

    // java.io.FilterInputStream.close()V
    override close(): void {
        this.input?.close();
    }
}
