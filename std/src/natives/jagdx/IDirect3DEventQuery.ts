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
