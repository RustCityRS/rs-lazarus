// Copied by rs-lazarus from its std/src/natives/jaclib/peer/IUnknown.ts into the RuneScape 2 (rev
// 714) client (built 2012-05-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jaclib.peer.IUnknown: a COM interface's reference count (jagdx's objects, `natives/peers`).

import type { ScriptClass } from '../../../jvm/jni';
import * as peers from '../../peers';

export const IUnknown: ScriptClass = {
    natives: {
        'AddRef()J': (self: object) => peers.addRef(peers.handleOf(self)),
    },
};
