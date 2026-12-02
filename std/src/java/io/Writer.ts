// java.io.Writer
export abstract class Writer {
    abstract writeText(text: string): void;
    // java.io.Writer.flush()V
    flush(): void {}
    // java.io.Writer.close()V
    close(): void {}
}
