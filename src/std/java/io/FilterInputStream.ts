// Copied by rs-lazarus from its std/src/java/io/FilterInputStream.ts into the Old School RuneScape
// (rev 165) client (built 2018-02-28), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { InputStream } from './InputStream';

// java.io.FilterInputStream
export class FilterInputStream extends InputStream {
    // java.io.FilterInputStream.in:Ljava/io/InputStream;
    protected input: InputStream | null;

    // java.io.FilterInputStream.<init>(Ljava/io/InputStream;)V
    constructor(input: InputStream | null = null) {
        super();
        this.input = input;
    }

    /** The wrapped stream, for synchronous readers that need to reach the in-memory source. */
    $inner(): InputStream | null {
        return this.input;
    }

    // java.io.FilterInputStream.<init>(Ljava/io/InputStream;)V
    override $jdkInit(input: InputStream | null): void {
        this.input = input;
    }

    // java.io.FilterInputStream.read()I
    override readByteValue(): number | Promise<number> {
        return this.input!.read();
    }

    // java.io.FilterInputStream.read([BII)I
    override readRange(b: Int8Array | null, off: number, len: number): number | Promise<number> {
        return this.input!.read(b, off, len);
    }

    // java.io.FilterInputStream.available()I
    override available(): number {
        return this.input?.available() ?? 0;
    }

    // java.io.FilterInputStream.close()V
    override close(): void {
        this.input?.close();
    }
}
