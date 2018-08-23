// Copied by rs-lazarus from its std/src/java/io/ObjectInputStream.ts into the Old School RuneScape
// (rev 174) client (built 2018-08-23), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { InputStream } from './InputStream';
import { StreamCorruptedException } from './StreamCorruptedException';

// java.io.ObjectInputStream
export class ObjectInputStream extends InputStream {
    private readonly input: InputStream | null;

    // java.io.ObjectInputStream.<init>(Ljava/io/InputStream;)V
    constructor(input: InputStream | null) {
        super();
        this.input = input;
    }

    // java.io.ObjectInputStream.readObject()Ljava/lang/Object;
    readObject(): unknown {
        if (this.input === null) {
            throw new StreamCorruptedException('Null input stream');
        }
        throw new StreamCorruptedException('Object deserialization unsupported');
    }
}
