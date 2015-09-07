// Copied by rs-lazarus from its std/src/natives/jaclib/peer/NativeHeapPeerReference.ts into the
// RuneScape 3 (rev 855) client (built 2015-09-07), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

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
