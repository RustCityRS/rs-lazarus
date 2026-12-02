import type { Image } from '../Image';

// java.awt.image.ImageObserver
export interface ImageObserver {
    // java.awt.image.ImageObserver.imageUpdate(Ljava/awt/Image;IIIII)Z
    imageUpdate(
        img: Image | null,
        infoflags: number,
        x: number,
        y: number,
        width: number,
        height: number,
    ): boolean;
}
