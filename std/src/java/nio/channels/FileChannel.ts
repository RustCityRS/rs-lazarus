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
