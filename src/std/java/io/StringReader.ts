// Copied by rs-lazarus from its std/src/java/io/StringReader.ts into the Old School RuneScape (rev
// 213) client (built 2023-04-13), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Reader } from './Reader';
import { IOException } from './IOException';
import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { NullPointerException } from '../lang/NullPointerException';

// java.io.StringReader
export class StringReader extends Reader {
    private pos = 0;
    private marked = 0;

    // java.io.StringReader.<init>(Ljava/lang/String;)V
    constructor(private text: string | null) {
        super();
        if (text === null) {
            throw new NullPointerException();
        }
    }

    // java.io.StringReader.read()I
    protected override readUnit(): number {
        if (this.text === null) {
            throw new IOException('Stream closed');
        }
        return this.pos === this.text.length ? -1 : this.text.charCodeAt(this.pos++);
    }

    // java.io.StringReader.markSupported()Z
    override markSupported(): boolean {
        return true;
    }

    // java.io.StringReader.mark(I)V
    override mark(limit: number): void {
        if (limit < 0) {
            throw new IllegalArgumentException();
        }
        if (this.text === null) {
            throw new IOException('Stream closed');
        }
        this.marked = this.pos;
    }

    // java.io.StringReader.reset()V
    override reset(): void {
        if (this.text === null) {
            throw new IOException('Stream closed');
        }
        this.pos = this.marked;
    }

    // java.io.StringReader.close()V
    override close(): void {
        this.text = null;
    }
}
