// Copied by rs-lazarus from its std/src/java/io/OutputStreamWriter.ts into the Old School RuneScape
// (rev 222) client (built 2024-05-21), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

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
