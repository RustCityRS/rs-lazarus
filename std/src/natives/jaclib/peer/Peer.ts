// jaclib.peer.Peer: native code caches PeerReference's members here; TypeScript reaches them
// through the class registry instead (`jniCallMethod`), so there is nothing to do.

import type { ScriptClass } from '../../../jvm/jni';

export const Peer: ScriptClass = {
    natives: {
        'init(Ljava/lang/Class;)V': () => {},
    },
};
