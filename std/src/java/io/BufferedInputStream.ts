import { FilterInputStream } from './FilterInputStream';
import type { InputStream } from './InputStream';

// java.io.BufferedInputStream
// The wrapped streams already buffer in memory, so reads pass straight through.
export class BufferedInputStream extends FilterInputStream {
    // java.io.BufferedInputStream.<init>(Ljava/io/InputStream;)V
    // java.io.BufferedInputStream.<init>(Ljava/io/InputStream;I)V
    constructor(input: InputStream | null, _size?: number) {
        super(input);
    }
}
