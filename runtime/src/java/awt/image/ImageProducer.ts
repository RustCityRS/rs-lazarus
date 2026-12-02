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
