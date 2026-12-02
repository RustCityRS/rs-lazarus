// java.io.OutputStream
export abstract class OutputStream {
    $jdkInit(..._args: unknown[]): void {}

    // java.io.OutputStream.write(I)V
    // java.io.OutputStream.write([BII)V
    write(b: Int8Array | number | null, off?: number, len?: number): void {
        void b;
        void off;
        void len;
    }

    // java.io.OutputStream.flush()V
    flush(): void {}

    // java.io.OutputStream.close()V
    close(): void {}
}
