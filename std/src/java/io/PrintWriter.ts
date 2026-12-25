import { Writer } from './Writer';

// java.io.PrintWriter
export class PrintWriter extends Writer {
    // java.io.PrintWriter.<init>(Ljava/io/Writer;)V
    constructor(private readonly out: Writer | null) {
        super();
    }

    // java.io.PrintWriter.write(Ljava/lang/String;)V
    override writeText(text: string): void {
        this.out?.writeText(text);
    }

    // java.io.PrintWriter.println(Ljava/lang/String;)V
    println(text?: string | null): void {
        this.out?.writeText((text ?? '') + '\n');
    }

    // java.io.PrintWriter.flush()V
    override flush(): void {
        this.out?.flush();
    }

    // java.io.PrintWriter.close()V
    override close(): void {
        this.out?.close();
    }
}
