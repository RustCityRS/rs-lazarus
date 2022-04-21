// Copied by rs-lazarus from its std/src/java/awt/image/ImageObserver.ts into the Old School
// RuneScape (rev 204) client (built 2022-04-21), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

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
