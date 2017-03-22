// Copied by rs-lazarus from its std/src/java/io/ObjectInputStream.ts into the Old School RuneScape
// (rev 139) client (built 2017-03-22), decompiled to TypeScript on 2026-12-25. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import { InputStream } from './InputStream';
import { StreamCorruptedException } from './StreamCorruptedException';

// java.io.ObjectInputStream
export class ObjectInputStream extends InputStream {
    // java.io.ObjectInputStream.<init>(Ljava/io/InputStream;)V
    constructor(private readonly input: InputStream | null) {
        super();
    }

    // java.io.ObjectInputStream.readObject()Ljava/lang/Object;
    readObject(): unknown {
        if (this.input === null) {
            throw new StreamCorruptedException('Null input stream');
        }
        throw new StreamCorruptedException('Object deserialization unsupported');
    }
}
