// jaclib.peer.IUnknown: a COM interface's reference count (jagdx's objects, `natives/peers`).

import type { ScriptClass } from '../../../jvm/jni';
import * as peers from '../../peers';

export const IUnknown: ScriptClass = {
    natives: {
        'AddRef()J': (self: object) => peers.addRef(peers.handleOf(self)),
    },
};
