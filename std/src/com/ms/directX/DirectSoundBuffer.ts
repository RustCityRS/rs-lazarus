import type { DSCursors } from './DSCursors';

// com.ms.directX.DirectSoundBuffer
export class DirectSoundBuffer {
    // com.ms.directX.DirectSoundBuffer.play(I)V
    play(_flags: number): void {
    }

    // com.ms.directX.DirectSoundBuffer.stop()V
    stop(): void {
    }

    // com.ms.directX.DirectSoundBuffer.setCurrentPosition(I)V
    setCurrentPosition(_position: number): void {
    }

    // com.ms.directX.DirectSoundBuffer.getCurrentPosition(Lcom/ms/directX/DSCursors;)V
    getCurrentPosition(cursors: DSCursors | null): void {
        if (cursors !== null) {
            cursors.play = 0;
            cursors.write = 0;
        }
    }

    // com.ms.directX.DirectSoundBuffer.writeBuffer(II[BI)V
    writeBuffer(_start: number, _length: number, _data: Int8Array | null, _flags: number): void {
    }
}
