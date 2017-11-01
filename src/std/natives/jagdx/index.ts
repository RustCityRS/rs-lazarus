// Copied by rs-lazarus from its std/src/natives/jagdx/index.ts into the RuneScape 3 (rev 887)
// client (built 2017-11-01), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { ensureWebGpuDevice } from '../../gpu';
import { registerScriptLibrary } from '../../jvm/jni';
import { jagdxBindings } from './bindings';
import { prepareRenderBindings } from '../../gpu/dx/render-link';

export const JagdxLibrary = {
    /** Loads jagdx.dll. The page device answers adapter queries in both ABIs. */
    async load(): Promise<boolean> {
        await ensureWebGpuDevice();
        registerScriptLibrary('jagdx', jagdxBindings, prepareRenderBindings());
        return true;
    },
};
