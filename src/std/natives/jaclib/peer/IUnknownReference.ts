// Copied by rs-lazarus from its std/src/natives/jaclib/peer/IUnknownReference.ts into the RuneScape
// 3 (rev 894) client (built 2018-05-17), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// jaclib.peer.IUnknownReference: releases a COM interface when its Java peer goes.

import type { ScriptClass } from '../../../jvm/jni';
import * as peers from '../../peers';

export const IUnknownReference: ScriptClass = {
    natives: {
        'releasePeer(J)J': (_self: object, handle: bigint) => peers.release(handle),
    },
};
