import { OutputStream } from './OutputStream';

// java.io.FilterOutputStream
export class FilterOutputStream extends OutputStream {
    // java.io.FilterOutputStream.<init>(Ljava/io/OutputStream;)V
    constructor(protected out: OutputStream | null) {
        super();
    }

    // java.io.FilterOutputStream.write(I)V
    // java.io.FilterOutputStream.write([BII)V
    override write(b: Int8Array | number | null, off?: number, len?: number): void {
        this.out?.write(b, off, len);
    }

    // java.io.FilterOutputStream.flush()V
    override flush(): void {
        this.out?.flush();
    }

    // java.io.FilterOutputStream.close()V
    override close(): void {
        this.out?.close();
    }
}
