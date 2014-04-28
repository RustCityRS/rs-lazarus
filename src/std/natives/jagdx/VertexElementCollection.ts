// Copied by rs-lazarus from its std/src/natives/jagdx/VertexElementCollection.ts into the RuneScape
// 3 (rev 805) client (built 2014-04-28), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

// jagdx.VertexElementCollection: the D3DVERTEXELEMENT9 list a vertex declaration is made from.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { ElementListStruct } from './resources';

function list(self: object): ElementListStruct {
    const value = peers.nativeOf<ElementListStruct>(self);
    if (value === null) throw new Error('IllegalStateException: VertexElementCollection released');
    return value;
}

export const VertexElementCollection: ScriptClass = {
    natives: {
        'init()V': (self: object) => {
            peers.attachPeer(self, new ElementListStruct());
        },
        'reset()V': (self: object) => {
            list(self).elements = [];
        },
        'addElement(IIIIII)V': (self: object, stream: number, type: number, method: number, usage: number, usageIndex: number, offset: number) => {
            list(self).elements.push({ stream, offset, type, method, usage, usageIndex });
        },
        // D3DDECL_END: the list is read whole.
        'finish()V': () => {},
    },
};
