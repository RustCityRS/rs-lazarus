import type { Component } from '../../../java/awt/Component';
import { ComFailException } from '../com/ComFailException';
import type { IUnknown } from '../com/IUnknown';
import type { DDSurfaceDesc } from './DDSurfaceDesc';
import type { IEnumModesCallback } from './IEnumModesCallback';

// com.ms.directX.DirectDraw
// Only reachable on the Microsoft JVM. There is no DirectDraw in the browser, so initialize fails.
export class DirectDraw {
    // com.ms.directX.DirectDraw.initialize(Lcom/ms/com/_Guid;)V
    initialize(_guid: unknown): void {
        throw new ComFailException('DirectDraw is not available');
    }

    // com.ms.directX.DirectDraw.setCooperativeLevel(Ljava/awt/Component;I)V
    setCooperativeLevel(_component: Component | null, _flags: number): void {
    }

    // com.ms.directX.DirectDraw.setDisplayMode(IIIII)V
    setDisplayMode(_width: number, _height: number, _bpp: number, _refreshRate: number, _flags: number): void {
    }

    // com.ms.directX.DirectDraw.restoreDisplayMode()V
    restoreDisplayMode(): void {
    }

    // com.ms.directX.DirectDraw.enumDisplayModes(ILcom/ms/directX/DDSurfaceDesc;Lcom/ms/com/IUnknown;Lcom/ms/directX/IEnumModesCallback;)V
    enumDisplayModes(
        _flags: number,
        _desc: DDSurfaceDesc | null,
        _context: IUnknown | null,
        _callback: IEnumModesCallback | null,
    ): void {
    }
}
