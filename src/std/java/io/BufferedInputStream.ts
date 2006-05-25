// Copied by rs-lazarus from its std/src/java/io/BufferedInputStream.ts into the RuneScape Classic
// (rev 203.2) client (built 2006-05-25), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { FilterInputStream } from './FilterInputStream';
import type { InputStream } from './InputStream';

// java.io.BufferedInputStream
// The wrapped streams already buffer in memory, so reads pass straight through.
export class BufferedInputStream extends FilterInputStream {
    // java.io.BufferedInputStream.<init>(Ljava/io/InputStream;)V
    // java.io.BufferedInputStream.<init>(Ljava/io/InputStream;I)V
    constructor(input: InputStream | null, _size?: number) {
        super(input);
    }
}
