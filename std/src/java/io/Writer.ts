import { NullPointerException } from '../lang/NullPointerException';

// java.io.Writer
export abstract class Writer {
    // java.io.Writer.write(I)V
    // java.io.Writer.write(Ljava/lang/String;)V
    write(value: string | number | null): void {
        if (value === null) {
            throw new NullPointerException();
        }
        this.writeText(typeof value === 'number' ? String.fromCharCode(value) : value);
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
