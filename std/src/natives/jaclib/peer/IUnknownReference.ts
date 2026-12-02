// jaclib.peer.IUnknownReference: releases a COM interface when its Java peer goes.

import type { ScriptClass } from '../../../jvm/jni';
import * as peers from '../../peers';

export const IUnknownReference: ScriptClass = {
    natives: {
        'releasePeer(J)J': (_self: object, handle: bigint) => peers.release(handle),
    },
};
