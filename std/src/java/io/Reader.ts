// java.io.Reader
export abstract class Reader {
    // Supplies lines to java.io.BufferedReader.readLine()Ljava/lang/String;
    abstract readLineInternal(): string | null;
    // java.io.Reader.close()V
    close(): void {}
}
