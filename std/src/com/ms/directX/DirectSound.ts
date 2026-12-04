import type { Component } from '../../../java/awt/Component';
import { ComFailException } from '../com/ComFailException';
import type { DSBufferDesc } from './DSBufferDesc';
import { DirectSoundBuffer } from './DirectSoundBuffer';
import type { WaveFormatEx } from './WaveFormatEx';

// com.ms.directX.DirectSound
// Only reachable on the Microsoft JVM. There is no DirectSound in the browser, so initialize fails.
export class DirectSound {
    // com.ms.directX.DirectSound.initialize(Lcom/ms/com/_Guid;)V
    initialize(_guid: unknown): void {
        throw new ComFailException('DirectSound is not available');
    }

    // com.ms.directX.DirectSound.setCooperativeLevel(Ljava/awt/Component;I)V
    setCooperativeLevel(_component: Component | null, _level: number): void {
    }

    // com.ms.directX.DirectSound.createSoundBuffer(Lcom/ms/directX/DSBufferDesc;Lcom/ms/directX/WaveFormatEx;)Lcom/ms/directX/DirectSoundBuffer;
    createSoundBuffer(_desc: DSBufferDesc | null, _format: WaveFormatEx | null): DirectSoundBuffer {
        return new DirectSoundBuffer();
    }
}
