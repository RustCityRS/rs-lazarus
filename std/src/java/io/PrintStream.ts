import { FilterOutputStream } from './FilterOutputStream';
import type { OutputStream } from './OutputStream';

// java.io.PrintStream
export class PrintStream extends FilterOutputStream {
    // java.io.PrintStream.<init>(Ljava/io/OutputStream;)V
    constructor(out: OutputStream | null = null, private readonly stderr = false) {
        super(out);
    }

    // java.io.PrintStream.println(Ljava/lang/String;)V
    // java.io.PrintStream.println(Ljava/lang/Object;)V
    println(message?: unknown): void {
        const text = message === undefined ? '' : String(message);
        if (this.stderr) {
            console.error(text);
        } else {
            console.log(text);
        }
    }
}
