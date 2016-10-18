// Copied by rs-lazarus from its std/src/gpu/dx/render-link.ts into the RuneScape 3 (rev 875) client
// (built 2016-10-18), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { RenderClient } from './render-client';
import { RenderWriter } from './render-ring';
import { RenderBackend, connectRenderer, renderWorkerAvailable } from '../worker/connection';
import type { ScriptClass } from '../../jvm/jni';
// The decompiler vendors the worker's entry and its imports through this type-only edge.
export type { RenderReplay } from './render-worker';

/** Defers the worker device until Java loads jagdx through either COM binding. */
export function prepareRenderBindings(): (() => Promise<Record<string, ScriptClass> | null>) | undefined {
    if (!renderWorkerAvailable(RenderBackend.DirectX)) return undefined;
    return async () => {
        const connection = await connectRenderer(RenderBackend.DirectX);
        return connection ? new RenderClient(connection.worker, new RenderWriter(connection.ring), connection.reply).bindings() : null;
    };
}
