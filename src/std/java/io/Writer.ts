// Copied by rs-lazarus from its std/src/java/io/Writer.ts into the RuneScape 530 client (built
// 2009-01-28), decompiled to TypeScript on 2026-12-05. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { NullPointerException } from '../lang/NullPointerException';

// java.io.Writer
export abstract class Writer {
    // java.io.Writer.write(I)V
    // java.io.Writer.write(Ljava/lang/String;)V
    write(value: string | number | null): void {
        if (value === null) {
            throw new NullPointerException();
        }
        this.writeText(typeof value === 'number' ? String.fromCharCode(value) : value);
    }

    // java.io.Writer.write(Ljava/lang/String;)V
    abstract writeText(text: string): void;

    // java.io.Writer.flush()V
    flush(): void {
    }

    // java.io.Writer.close()V
    close(): void {
    }
}
