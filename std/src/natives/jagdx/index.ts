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
