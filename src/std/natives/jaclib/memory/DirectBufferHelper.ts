// Copied by rs-lazarus from its std/src/natives/jaclib/memory/DirectBufferHelper.ts into the
// RuneScape 2 (rev 758) client (built 2013-04-22), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import Buffer from '../../../java/nio/Buffer';
import { bufferByteView } from '../../../java/nio/BufferBytes';
import type { ScriptClass } from '../../../jvm/jni';
import * as memory from '../../memory';

const allocations = new FinalizationRegistry<bigint>(memory.free);

export const DirectBufferHelper: ScriptClass = {
    natives: {
        // 742 jaclib.memory.DirectBufferHelper.getDirectBufferAddress(Ljava/lang/Object;)J, JNI GetDirectBufferAddress.
        'getDirectBufferAddress(Ljava/lang/Object;)J': (_cls, buffer: unknown) => {
            if (!(buffer instanceof Buffer) || !buffer.isDirect()) return 0n;
            buffer.storage.pin(source => {
                const size = source.length;
                const address = memory.allocate(size);
                memory.view(address, size).set(source);
                allocations.register(buffer.storage, address);
                return () => memory.view(address, size);
            });
            return BigInt(bufferByteView(buffer, 0, buffer.capacity()).byteOffset);
        },
    },
};
