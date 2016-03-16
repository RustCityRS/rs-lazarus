// Copied by rs-lazarus from its std/src/java/io/StringWriter.ts into the Old School RuneScape (rev
// 109) client (built 2016-03-16), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { StringBuffer } from '../lang/StringBuffer';
import { Writer } from './Writer';

// java.io.StringWriter
export class StringWriter extends Writer {
    // java.io.StringWriter.buf:Ljava/lang/StringBuffer;
    private readonly buf = new StringBuffer();

    // java.io.StringWriter.write(Ljava/lang/String;)V
    override writeText(text: string): void {
        this.buf.append(text);
    }

    // java.io.StringWriter.getBuffer()Ljava/lang/StringBuffer;
    getBuffer(): StringBuffer {
        return this.buf;
    }

    // java.io.StringWriter.toString()Ljava/lang/String;
    override toString(): string {
        return this.buf.toString();
    }
}
