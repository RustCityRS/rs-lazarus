import { NullPointerException } from '../lang/NullPointerException';

// java.io.Writer
export abstract class Writer {
    // java.io.Writer.write(I)V
    // java.io.Writer.write(Ljava/lang/String;)V
    // java.io.Writer.write(Ljava/lang/String;II)V
    // java.io.Writer.write([CII)V
    write(value: string | number | Uint16Array | null, offset?: number, length?: number): void {
        if (value === null) {
            throw new NullPointerException();
        }
        if (typeof value === 'number') {
            this.writeText(String.fromCharCode(value & 0xffff));
            return;
        }
        if (typeof value === 'string') {
            if (offset !== undefined && length !== undefined) {
                this.writeText(value.slice(offset, offset + length));
            } else {
                this.writeText(value);
            }
            return;
        }
        const start = offset ?? 0;
        const end = length !== undefined ? start + length : value.length;
        let out = '';
        for (let i = start; i < end; i++) {
            out += String.fromCharCode(value[i]);
        }
        this.writeText(out);
    }

    // java.io.Writer.write(Ljava/lang/String;)V
    abstract writeText(text: string): void;

    // java.io.Writer.flush()V
    flush(): void {
    }

    // java.io.Writer.close()V
    close(): void {
    }
}
