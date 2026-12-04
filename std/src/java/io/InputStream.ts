// java.io.InputStream
export abstract class InputStream {
    // java.io.InputStream.<init>()V
    $jdkInit(..._args: unknown[]): void {}

    // java.io.InputStream.read()I
    read(): Promise<number>;
    // java.io.InputStream.read([BII)I
    read(b: Int8Array | null, off: number, len: number): Promise<number>;
    // Implements the java.io.InputStream.read overloads above.
    async read(_b?: Int8Array | null, _off?: number, _len?: number): Promise<number> {
        return -1;
    }

    // java.io.InputStream.available()I
    available(): number {
        return 0;
    }

    // java.io.InputStream.close()V
    close(): void {}
}
