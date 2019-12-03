// Copied by rs-lazarus from its std/src/java/awt/image/ImageProducer.ts into the Old School
// RuneScape (rev 187) client (built 2019-12-03), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type { ImageConsumer } from './ImageConsumer';

// java.awt.image.ImageProducer
export interface ImageProducer {
    // java.awt.image.ImageProducer.addConsumer(Ljava/awt/image/ImageConsumer;)V
    addConsumer(ic: ImageConsumer | null): void;
    // java.awt.image.ImageProducer.isConsumer(Ljava/awt/image/ImageConsumer;)Z
    isConsumer(ic: ImageConsumer | null): boolean;
    // java.awt.image.ImageProducer.removeConsumer(Ljava/awt/image/ImageConsumer;)V
    removeConsumer(ic: ImageConsumer | null): void;
    // java.awt.image.ImageProducer.startProduction(Ljava/awt/image/ImageConsumer;)V
    startProduction(ic: ImageConsumer | null): void;
    // java.awt.image.ImageProducer.requestTopDownLeftRightResend(Ljava/awt/image/ImageConsumer;)V
    requestTopDownLeftRightResend(ic: ImageConsumer | null): void;
}
