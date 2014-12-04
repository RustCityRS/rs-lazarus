// Copied by rs-lazarus from its std/src/natives/jaggl/index.ts into the RuneScape 3 (rev 831)
// client (built 2014-12-04), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jaggl: Jagex's OpenGL binding, implemented in TypeScript over the WebGPU GL driver.

import { ensureWebGpuDevice } from '../../gpu';
import { registerScriptLibrary } from '../../jvm/jni';
import { OpenGL } from './OpenGL';
import { LegacyContext, LegacyOpenGL, LegacyX11Dri } from './legacy';
import { JagglNativeHeap, JagglNativeStream } from './memory';
import { prepareGlRenderer } from '../../gpu/gl/render-client';
import { RenderBackend, renderWorkerAvailable } from '../../gpu/worker/connection';

export const JagglLibrary = {
    /**
     * Makes `jaggl.dll` / `libjaggl.so` loadable, acquiring the page's WebGPU device first. Without
     * one the library still loads, and OpenGL.init returns 0, which the client takes as "no OpenGL".
     */
    async load(): Promise<boolean> {
        await ensureWebGpuDevice();
        registerScriptLibrary(
            'jaggl',
            {
                'jaggl/OpenGL': OpenGL,
                'jaggl/context': LegacyContext,
                'jaggl/opengl': LegacyOpenGL,
                'jaggl/X11/dri': LegacyX11Dri,
                'jaggl/memory/NativeHeap': JagglNativeHeap,
                'jaggl/memory/NativeStream': JagglNativeStream,
            },
            renderWorkerAvailable(RenderBackend.OpenGL)
                ? async () => {
                    await prepareGlRenderer();
                    return null;
                }
                : undefined,
        );
        return true;
    },
};
