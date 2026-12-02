import { FilterOutputStream } from './FilterOutputStream';
import type { OutputStream } from './OutputStream';

// java.io.PrintStream
export class PrintStream extends FilterOutputStream {
    // java.io.PrintStream.<init>(Ljava/io/OutputStream;)V
    constructor(out: OutputStream | null = null) {
        super(out);
    }

    // java.io.PrintStream.println(Ljava/lang/String;)V
    println(message?: string | null): void {
        console.log(message ?? '');
    }
}
