import { FilterOutputStream } from './FilterOutputStream';
import type { OutputStream } from './OutputStream';

// java.io.PrintStream
export class PrintStream extends FilterOutputStream {
    // java.io.PrintStream.<init>(Ljava/io/OutputStream;)V
    constructor(out: OutputStream | null = null, private readonly stderr = false) {
        super(out);
    }

    private pending = '';

    // java.io.PrintStream.print(Ljava/lang/String;)V
    // java.io.PrintStream.print(Ljava/lang/Object;)V
    print(message: unknown): void {
        // The console has no partial lines, so text waits for the next println.
        this.pending += String(message);
    }

    // java.io.PrintStream.println(Ljava/lang/String;)V
    // java.io.PrintStream.println(Ljava/lang/Object;)V
    println(message?: unknown): void {
        const text = this.pending + (message === undefined ? '' : String(message));
        this.pending = '';
        if (this.stderr) {
            console.error(text);
        } else {
            console.log(text);
        }
    }
}
