// Copied by rs-lazarus from its std/src/java/io/PrintWriter.ts into the Old School RuneScape (rev
// 204) client (built 2022-04-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { Writer } from './Writer';

// java.io.PrintWriter
export class PrintWriter extends Writer {
    // java.io.PrintWriter.out:Ljava/io/Writer;
    private readonly out: Writer | null;

    // java.io.PrintWriter.<init>(Ljava/io/Writer;)V
    constructor(out: Writer | null) {
        super();
        this.out = out;
    }

    // java.io.PrintWriter.write(Ljava/lang/String;)V
    override writeText(text: string): void {
        this.out?.writeText(text);
    }

    // java.io.PrintWriter.println(Ljava/lang/String;)V
    println(text?: string | null): void {
        this.out?.writeText((text ?? '') + '\n');
    }

    // java.io.PrintWriter.flush()V
    override flush(): void {
        this.out?.flush();
    }

    // java.io.PrintWriter.close()V
    override close(): void {
        this.out?.close();
    }
}
