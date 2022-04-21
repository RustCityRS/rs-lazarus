// Copied by rs-lazarus from its std/src/java/nio/channels/FileChannel.ts into the Old School
// RuneScape (rev 204) client (built 2022-04-21), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.nio.channels.FileChannel
export class FileChannel {
    // Creates the channel view owned by java.io.FileInputStream.
    constructor(private readonly lengthInBytes: () => bigint) {
    }

    // java.nio.channels.FileChannel.size()J
    size(): bigint {
        return this.lengthInBytes();
    }
}
