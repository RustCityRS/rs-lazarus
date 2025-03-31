// Copied by rs-lazarus from its std/src/java/io/InputStreamReader.ts into the Old School RuneScape
// (rev 230) client (built 2025-03-31), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { IOException } from './IOException';
import { NullPointerException } from '../lang/NullPointerException';
import { ByteArrayInputStream } from './ByteArrayInputStream';
import { FilterInputStream } from './FilterInputStream';
import type { InputStream } from './InputStream';
import { Reader } from './Reader';

// Reader.readLine is synchronous, so the bytes must already be in memory: unwrap filter streams
// down to a ByteArrayInputStream (what URL.openStream returns) and take everything it holds.
function drainSync(stream: InputStream | null): Uint8Array | null {
    if (stream instanceof ByteArrayInputStream) return stream.readAllRemainingSync();
    if (stream instanceof FilterInputStream) return drainSync(stream.$inner());
    return null;
}

// java.io.InputStreamReader
export class InputStreamReader extends Reader {
    private bytes: Uint8Array | null = null;
    private pos = 0;

    // java.io.InputStreamReader.<init>(Ljava/io/InputStream;)V
    constructor(private input: InputStream | null) {
        super();
        if (input === null) {
            throw new NullPointerException();
        }
    }

    // java.io.InputStreamReader.read()I
    protected override readUnit(): number {
        if (!this.input) {
            throw new IOException('Stream closed');
        }
        if (!this.bytes) {
            this.bytes = drainSync(this.input);
            if (!this.bytes) {
                throw new IOException('Input stream is not available for synchronous decoding');
            }
        }
        return this.pos >= this.bytes.length ? -1 : this.bytes[this.pos++];
    }

    // java.io.InputStreamReader.close()V
    override close(): void {
        this.input?.close();
        this.input = null;
        this.bytes = null;
    }
}
