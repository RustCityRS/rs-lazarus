// Copied by rs-lazarus from its std/src/natives/jagdx/IDirect3DEventQuery.ts into the RuneScape 2
// (rev 650) client (built 2011-05-27), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// jagdx.IDirect3DEventQuery: the client's glFinish. Queued GPU work is the browser's to schedule, so
// every issued event reads as reached.

import type { ScriptClass } from '../../jvm/jni';
import { D3D_OK } from './resources';

export const IDirect3DEventQuery: ScriptClass = {
    natives: {
        'Issue()I': () => D3D_OK,
        'IsSignaled()I': () => D3D_OK,
    },
};
