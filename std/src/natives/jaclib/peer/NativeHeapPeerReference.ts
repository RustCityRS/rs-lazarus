// jaclib.peer.NativeHeapPeerReference: frees a plain native object (one of jagdx's structs or
// buffers) when its Java peer goes.

import type { ScriptClass } from '../../../jvm/jni';
import * as peers from '../../peers';

export const NativeHeapPeerReference: ScriptClass = {
    natives: {
        'releasePeer(J)J': (_self: object, handle: bigint) => {
            peers.free(handle);
            return 0n;
        },
    },
};
