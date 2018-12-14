// Copied by rs-lazarus from its std/src/java/lang/ProcessBuilder.ts into the RuneScape 3 (rev 902)
// client (built 2018-12-14), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { IOException } from '../io/IOException';
import { ArrayIndexOutOfBoundsException } from './ArrayIndexOutOfBoundsException';
import { NullPointerException } from './NullPointerException';
import type { Process } from './Process';

// java.lang.ProcessBuilder
export class ProcessBuilder {
    // java.lang.ProcessBuilder.command:Ljava/util/List;
    private readonly command: (string | null)[];

    // java.lang.ProcessBuilder.<init>([Ljava/lang/String;)V
    constructor(command: (string | null)[] | null) {
        if (command === null) {
            throw new NullPointerException();
        }
        this.command = command.slice();
    }

    // java.lang.ProcessBuilder.start()Ljava/lang/Process;
    start(): Process {
        if (this.command.includes(null)) {
            throw new NullPointerException();
        }
        if (this.command.length === 0) {
            throw new ArrayIndexOutOfBoundsException(0);
        }
        for (const argument of this.command) {
            if (argument!.includes('\0')) {
                throw new IOException('invalid null character in command');
            }
        }
        throw new IOException(`Cannot run program "${this.command[0]}": the browser cannot launch processes`);
    }
}
