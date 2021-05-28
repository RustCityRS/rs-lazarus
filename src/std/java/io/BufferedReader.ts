// Copied by rs-lazarus from its std/src/java/io/BufferedReader.ts into the Old School RuneScape
// (rev 197) client (built 2021-05-28), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { Reader } from './Reader';
import { IOException } from './IOException';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { NullPointerException } from '../lang/NullPointerException';

// java.io.BufferedReader
export class BufferedReader extends Reader {
    private buffer = new Uint16Array(8192);
    private pos = 0;
    private end = 0;
    private marked = -1;
    private readAhead = 0;
    private skipLF = false;
    private markedSkipLF = false;

    // java.io.BufferedReader.<init>(Ljava/io/Reader;)V
    constructor(private input: Reader | null) {
        super();
        if (!input) {
            throw new NullPointerException();
        }
    }

    // Refills java.io.BufferedReader and reads one buffered unit before newline handling.
    private nextUnit(): number {
        if (!this.input) {
            throw new IOException('Stream closed');
        }
        if (this.pos < this.end) {
            return this.buffer[this.pos++];
        }
        if (this.marked >= 0 && this.pos - this.marked < this.readAhead) {
            this.buffer.copyWithin(0, this.marked, this.end);
            this.pos -= this.marked;
            this.marked = 0;
            if (this.pos === this.buffer.length) {
                const grown = new Uint16Array(Math.min(this.readAhead, this.pos * 2));
                grown.set(this.buffer);
                this.buffer = grown;
            }
        } else {
            this.marked = -1;
            this.pos = 0;
        }
        this.end = this.pos;
        const n = this.input.read(this.buffer, this.pos, this.buffer.length - this.pos);
        if (n < 0) {
            return -1;
        }
        this.end += n;
        return this.buffer[this.pos++];
    }

    // java.io.BufferedReader.read()I
    protected override readUnit(): number {
        let ch = this.nextUnit();
        if (this.skipLF && ch === 10) {
            ch = this.nextUnit();
        }
        this.skipLF = false;
        return ch;
    }

    // java.io.BufferedReader.readLine()Ljava/lang/String;
    readLine(): string | null {
        let line = '';
        for (;;) {
            const c = this.readUnit();
            if (c < 0) {
                return line || null;
            }
            if (c === 10 || c === 13) {
                this.skipLF = c === 13;
                return line;
            }
            line += String.fromCharCode(c);
        }
    }

    // java.io.BufferedReader.markSupported()Z
    override markSupported(): boolean {
        return true;
    }

    // java.io.BufferedReader.mark(I)V
    override mark(limit: number): void {
        if (limit < 0) {
            throw new IllegalArgumentException();
        }
        if (!this.input) {
            throw new IOException('Stream closed');
        }
        this.marked = this.pos;
        this.readAhead = limit;
        this.markedSkipLF = this.skipLF;
    }

    // java.io.BufferedReader.reset()V
    override reset(): void {
        if (!this.input || this.marked < 0) {
            throw new IOException('Mark invalid');
        }
        this.pos = this.marked;
        this.skipLF = this.markedSkipLF;
    }

    // java.io.BufferedReader.close()V
    override close(): void {
        this.input?.close();
        this.input = null;
    }
}
