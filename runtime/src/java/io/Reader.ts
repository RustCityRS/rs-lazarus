// java.io.Reader
export abstract class Reader {
    abstract readLineInternal(): string | null;
    // java.io.Reader.close()V
    close(): void {}
}
