// jaclib: Jagex's native support library (native heaps and buffers, COM peers, hardware info),
// implemented in TypeScript, one module per class whose natives it provides.

import { registerScriptLibrary } from '../../jvm/jni';
import { HardwareInfo } from './hardware_info/HardwareInfo';
import { NativeHeap } from './memory/heap/NativeHeap';
import { DirectBufferHelper } from './memory/DirectBufferHelper';
import { NativeBuffer } from './memory/NativeBuffer';
import { Stream } from './memory/Stream';
import { IUnknown } from './peer/IUnknown';
import { IUnknownReference } from './peer/IUnknownReference';
import { NativeHeapPeerReference } from './peer/NativeHeapPeerReference';
import { Peer } from './peer/Peer';

export const JaclibLibrary = {
    /** Makes `jaclib.dll` / `libjaclib.so` loadable. */
    async load(): Promise<boolean> {
        registerScriptLibrary('jaclib', {
            'jaclib/hardware_info/HardwareInfo': HardwareInfo,
            'jaclib/memory/heap/NativeHeap': NativeHeap,
            'jaclib/memory/DirectBufferHelper': DirectBufferHelper,
            'jaclib/memory/NativeBuffer': NativeBuffer,
            'jaclib/memory/Stream': Stream,
            'jaclib/peer/IUnknown': IUnknown,
            'jaclib/peer/IUnknownReference': IUnknownReference,
            'jaclib/peer/NativeHeapPeerReference': NativeHeapPeerReference,
            'jaclib/peer/Peer': Peer,
        });
        return true;
    },
};
