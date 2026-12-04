import { javaUtf8Bytes } from '../../jvm/utf8';
import { Writer } from './Writer';
import { IOException } from './IOException';
import type { OutputStream } from './OutputStream';
import { NullPointerException } from '../lang/NullPointerException';

// java.io.OutputStreamWriter
export class OutputStreamWriter extends Writer {
    private pending = '';

    // java.io.OutputStreamWriter.<init>(Ljava/io/OutputStream;)V
    constructor(private output: OutputStream | null) {
        super();
        if (output === null) {
            throw new NullPointerException();
        }
    }

    // java.io.OutputStreamWriter.write(Ljava/lang/String;)V
    override writeText(text: string): void {
        if (!this.output) {
            throw new IOException('Stream closed');
        }
        this.pending += text;
    }

    // java.io.OutputStreamWriter.flush()V
    override flush(): void {
        if (!this.output) {
            throw new IOException('Stream closed');
        }
        const bytes = javaUtf8Bytes(this.pending);
        this.output.write(new Int8Array(bytes.buffer, bytes.byteOffset, bytes.length), 0, bytes.length);
        this.pending = '';
        this.output.flush();
    }

    // java.io.OutputStreamWriter.close()V
    override close(): void {
        if (this.output) {
            try {
                this.flush();
            } finally {
                this.output.close();
                this.output = null;
            }
        }
    }
}
