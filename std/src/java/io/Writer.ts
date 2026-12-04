// java.io.Writer
export abstract class Writer {
    // java.io.Writer.write(Ljava/lang/String;)V
    abstract writeText(text: string): void;
    // java.io.Writer.flush()V
    flush(): void {}
    // java.io.Writer.close()V
    close(): void {}
}
