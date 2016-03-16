// Copied by rs-lazarus from its std/src/java/awt/MediaTracker.ts into the Old School RuneScape (rev
// 109) client (built 2016-03-16), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import type { Component } from './Component';
import type { Image } from './Image';

// java.awt.MediaTracker
export class MediaTracker {
    private readonly images: Image[] = [];

    // java.awt.MediaTracker.<init>(Ljava/awt/Component;)V
    constructor(_comp: Component | null) {
    }

    // java.awt.MediaTracker.addImage(Ljava/awt/Image;I)V
    addImage(img: Image | null, _id: number): void {
        if (img) {
            this.images.push(img);
        }
    }

    // java.awt.MediaTracker.isErrorAny()Z
    isErrorAny(): boolean {
        return this.images.some(image => image.decodeFailed);
    }

    // java.awt.MediaTracker.waitForAll()V
    async waitForAll(): Promise<void> {
        const pending: Promise<void>[] = [];
        for (const img of this.images) {
            if (img.decodePromise) {
                pending.push(img.decodePromise);
            }
        }
        if (pending.length > 0) {
            await Promise.all(pending);
        }
    }
}
