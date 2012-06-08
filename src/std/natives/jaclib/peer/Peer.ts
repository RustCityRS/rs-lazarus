// Copied by rs-lazarus from its std/src/natives/jaclib/peer/Peer.ts into the RuneScape 2 (rev 719)
// client (built 2012-06-08), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jaclib.peer.Peer: native code caches PeerReference's members here; TypeScript reaches them
// through the class registry instead (`jniCallMethod`), so there is nothing to do.

import type { ScriptClass } from '../../../jvm/jni';

export const Peer: ScriptClass = {
    natives: {
        'init(Ljava/lang/Class;)V': () => {},
    },
};
