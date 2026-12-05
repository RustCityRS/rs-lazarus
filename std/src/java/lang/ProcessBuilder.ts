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
