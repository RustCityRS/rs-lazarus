// Copied by rs-lazarus from its std/src/java/io/StringWriter.ts into the RuneScape 530 client
// (built 2009-01-28), decompiled to TypeScript on 2026-12-05. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Writer } from './Writer';

// java.io.StringWriter
export class StringWriter extends Writer {
    // java.io.StringWriter.buf:Ljava/lang/StringBuffer;
    private buf = '';

    // java.io.StringWriter.write(Ljava/lang/String;)V
    override writeText(text: string): void {
        this.buf += text;
    }

    // java.io.StringWriter.toString()Ljava/lang/String;
    override toString(): string {
        return this.buf;
    }
}
