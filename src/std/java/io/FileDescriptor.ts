// Copied by rs-lazarus from its std/src/java/io/FileDescriptor.ts into the RuneScape 3 (rev 828)
// client (built 2014-11-04), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.io.FileDescriptor
export class FileDescriptor {
    // Binds the descriptor to its backing file when opened by java.io.RandomAccessFile.
    constructor(private readonly flush: () => void | Promise<void>) {
    }

    // java.io.FileDescriptor.sync()V
    async sync(): Promise<void> {
        await this.flush();
    }
}
