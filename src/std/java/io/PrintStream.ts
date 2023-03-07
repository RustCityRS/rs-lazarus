// Copied by rs-lazarus from its std/src/java/io/PrintStream.ts into the Old School RuneScape (rev
// 212) client (built 2023-03-07), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { FilterOutputStream } from './FilterOutputStream';
import type { OutputStream } from './OutputStream';

// java.io.PrintStream
export class PrintStream extends FilterOutputStream {
    // java.io.PrintStream.<init>(Ljava/io/OutputStream;)V
    constructor(out: OutputStream | null = null, private readonly stderr = false) {
        super(out);
    }

    // java.io.PrintStream.println(Ljava/lang/String;)V
    // java.io.PrintStream.println(Ljava/lang/Object;)V
    println(message?: unknown): void {
        const text = message === undefined ? '' : String(message);
        if (this.stderr) {
            console.error(text);
        } else {
            console.log(text);
        }
    }
}
