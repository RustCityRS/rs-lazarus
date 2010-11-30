// Copied by rs-lazarus from its std/src/natives/jagex3/hw3d.ts into the RuneScape 2 (rev 632)
// client (built 2010-11-30), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// hw3d: fills the X toolkits' vertex buffers (jagex3.graphics2.hw.NativeInterface), C compiled to
// WebAssembly (`std/csrc/hw3d`) and driven through the JNI bridge.
//
// It works in the client's native memory (`natives/memory`), which it imports: the buffers it
// fills are jaclib heap buffers and mapped GL buffers, and it writes them in place. Its malloc
// goes to the same allocator (`csrc/native-memory`).

import { JniLibrary } from '../../jvm/jni';
import * as memory from '../memory';

function hw3dImports(): WebAssembly.Imports {
    return {
        env: { memory: memory.nativeMemory() },
        lazarus_native: {
            allocate: (size: number): number => {
                try {
                    return Number(memory.allocate(size >>> 0));
                } catch {
                    return 0;
                }
            },
            release: (address: number): void => memory.free(BigInt(address >>> 0)),
            size_at: (address: number): number => memory.sizeAt(BigInt(address >>> 0)),
            owns: (address: number, length: number): number => (memory.owns(address >>> 0, length >>> 0) ? 1 : 0),
        },
    };
}

export const Hw3dLibrary = {
    /** Instantiates hw3d so that `System.load` of `hw3d.dll` / `libhw3d.so` links its natives. */
    async load(url = '/wasm/hw3d.wasm'): Promise<boolean> {
        const lib = await JniLibrary.load('hw3d', url, hw3dImports);
        if (lib === null) return false;
        // Its static data and stack must sit below the first block of native memory.
        const heapBase = lib.exported('__heap_base');
        const end = heapBase instanceof WebAssembly.Global ? Number(heapBase.value) : 0;
        if (end > memory.RESERVED) throw new Error(`hw3d's static area (${end} bytes) overlaps native memory`);
        return true;
    },
};
